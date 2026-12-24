//! 逐行意見：新增、改、標成解決、送給 agent、放進核可當 review 留言。視窗與命令列都呼叫這裡。

pub mod ai;
mod submit;

use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use uuid::Uuid;

use super::inspect::{self, Target};
use super::{Context, session};
use crate::model::remark::{self, Place, Remark, Remarks, State};
use crate::model::review::Version;
use crate::model::session::Receiver;
use am_chat::quote::fenced;
use am_core::locale::{tr, tr_in};
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_git::changes;
pub use submit::{Order, check_waiting, reopen, review, submit};

/// 意見寫在哪裡：一個資料夾現在的檔案，或某個 MR 的某一版
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub target: Target,
    pub version: Option<Version>,
}

impl From<Target> for Origin {
    fn from(target: Target) -> Self {
        Self { target, version: None }
    }
}

impl Origin {
    /// 這裡的意見：看 MR 時跟著 MR（不管從哪個 checkout 看），否則跟著 repo，每個 worktree 各自一份
    fn of<'all>(&self, all: &'all mut Remarks) -> &'all mut Vec<Remark> {
        match &self.version {
            Some(version) => all.requests.entry(version.request.clone()).or_default(),
            None => all.folders.entry(root(&self.target).to_path_buf()).or_default(),
        }
    }

    /// `path` 改動之後（`removed` 是改動之前）的內容。看 MR 時不讀工作目錄：那裡可能是別的分支
    fn text(&self, path: &str, removed: bool) -> Outcome<String> {
        let top = root(&self.target);
        match &self.version {
            Some(version) => {
                let (commit, name) = if removed {
                    (&version.start, original(&self.target, &version.commit, path))
                } else {
                    (&version.head, path.to_owned())
                };
                am_git::file_at(top, commit, &name)
                    .ok_or_else(|| Problem::Refused(trf!("{path} is not in this version of the MR", path)))
            }
            None if removed => am_git::file_at(top, "HEAD", path)
                .ok_or_else(|| Problem::Refused(trf!("{path} is not in the last commit", path))),
            None => {
                let file = top.join(path);
                fs::read_to_string(&file).map_err(|error| Problem::io(tr("read"), &file, &error))
            }
        }
    }
}

/// `path` 在改名之前的路徑；沒有改名就是它自己
fn original(target: &Target, commit: &str, path: &str) -> String {
    let files = inspect::commit_files(target, commit).unwrap_or_default();
    files.into_iter().find(|one| one.path == path).and_then(|one| one.original).unwrap_or_else(|| path.to_owned())
}

fn refused<T>(reason: &str) -> Outcome<T> {
    Err(Problem::Refused(reason.to_owned()))
}

/// 意見跟著 repo（每個 worktree 各自一份）；不在 repo 裡就跟著資料夾
pub fn root(target: &Target) -> &Path {
    target.top.as_deref().unwrap_or(&target.directory)
}

pub fn list(context: &Context, origin: &Origin) -> Outcome<Vec<Remark>> {
    let mut all = context.remarks.load()?;
    Ok(origin.of(&mut all).split_off(0))
}

fn numbered(text: &str) -> Vec<(usize, &str)> {
    (1..).zip(text.lines()).collect()
}

/// 現在的第 `line` 到 `last` 行；`removed` 是改動之前（看 MR 時是分出來的地方，否則是上一個 commit）的行
pub fn place(origin: &Origin, path: &str, (line, last): (usize, usize), removed: bool) -> Outcome<Place> {
    let text = origin.text(path, removed)?;
    let missing = || Problem::Refused(trf!("{path} has no line {line}", path, line = last));
    Place::take(&numbered(&text), path, removed, (line, last)).ok_or_else(missing)
}

/// 那幾行現在從第幾行開始；檔案不在了或內容改掉了是 `None`
pub fn current(origin: &Origin, place: &Place) -> Option<usize> {
    let text = origin.text(&place.path, place.removed).ok()?;
    place.find(&numbered(&text)).map(|found| found.line)
}

fn new_id() -> String {
    Uuid::new_v4().simple().to_string().chars().take(8).collect()
}

pub fn add(context: &Context, origin: &Origin, place: Place, body: &str) -> Outcome<Remark> {
    let body = body.trim();
    if body.is_empty() {
        return refused(tr("A comment cannot be empty"));
    }
    let added = Remark {
        id: new_id(),
        place,
        body: body.to_owned(),
        state: State::Open,
        topic: None,
        head: origin.version.as_ref().map(|one| one.head.clone()),
        card: None,
        created: Timestamp::now().as_second(),
    };
    context.remarks.update(|all| {
        origin.of(all).push(added.clone());
        Ok(())
    })?;
    Ok(added)
}

fn change(context: &Context, origin: &Origin, id: &str, change: impl FnOnce(&mut Remark)) -> Outcome {
    context.remarks.update(|all| {
        change(remark::find(origin.of(all), id)?);
        Ok(())
    })
}

/// 改過的要再送一次；改了 AI 建議的等於留下它
pub fn edit(context: &Context, origin: &Origin, id: &str, body: &str) -> Outcome {
    let body = body.trim();
    if body.is_empty() {
        return refused(tr("A comment cannot be empty"));
    }
    check_waiting(context, origin, id)?;
    change(context, origin, id, |one| {
        if one.body != body || one.state == State::Suggested {
            body.clone_into(&mut one.body);
            one.state = State::Open;
            one.card = None;
        }
    })
}

/// 標成解決，或拿掉標記（變回還沒送）
pub fn resolve(context: &Context, origin: &Origin, id: &str, resolved: bool) -> Outcome {
    if !resolved {
        check_waiting(context, origin, id)?;
    }
    change(context, origin, id, |one| one.state = if resolved { State::Resolved } else { State::Open })
}

pub fn remove(context: &Context, origin: &Origin, id: &str) -> Outcome {
    check_waiting(context, origin, id)?;
    context.remarks.update(|all| {
        let remarks = origin.of(all);
        let found = remark::find(remarks, id)?.id.clone();
        remarks.retain(|one| one.id != found);
        Ok(())
    })
}

/// 留下或丟掉 AI 建議的；`only` 是空的就是全部。回傳幾則，已經決定過的不算
fn decide(context: &Context, origin: &Origin, only: &[String], keep: bool) -> Outcome<usize> {
    let mut decided = 0;
    context.remarks.update(|all| {
        let remarks = origin.of(all);
        let wanted = only.iter().map(|id| Ok(remark::find(remarks, id)?.id.clone())).collect::<Outcome<Vec<_>>>()?;
        let chosen = |one: &Remark| one.state == State::Suggested && (wanted.is_empty() || wanted.contains(&one.id));
        decided = remarks.iter().filter(|one| chosen(one)).count();
        if keep {
            remarks.iter_mut().filter(|one| chosen(one)).for_each(|one| one.state = State::Open);
        } else {
            remarks.retain(|one| !chosen(one));
        }
        Ok(())
    })?;
    if decided == 0 { refused(tr("There are no suggestions to decide on")) } else { Ok(decided) }
}

/// 留下 AI 建議的，跟自己寫的一樣等著送出
pub fn accept(context: &Context, origin: &Origin, only: &[String]) -> Outcome<usize> {
    decide(context, origin, only, true)
}

pub fn dismiss(context: &Context, origin: &Origin, only: &[String]) -> Outcome<usize> {
    decide(context, origin, only, false)
}

/// 清掉已解決的，回傳清了幾則
pub fn clear(context: &Context, origin: &Origin) -> Outcome<usize> {
    let mut cleared = 0;
    context.remarks.update(|all| {
        let remarks = origin.of(all);
        let before = remarks.len();
        remarks.retain(|one| one.state != State::Resolved);
        cleared = before.saturating_sub(remarks.len());
        Ok(())
    })?;
    Ok(cleared)
}

/// 還沒送出去的；`only` 不空時只取這幾則（送過的也可以再送）
fn chosen(context: &Context, origin: &Origin, only: &[String]) -> Outcome<Vec<Remark>> {
    let mut all = list(context, origin)?;
    let found = if only.is_empty() {
        all.into_iter().filter(|one| one.state == State::Open).collect()
    } else {
        only.iter().map(|id| remark::find(&mut all, id).cloned()).collect::<Outcome<Vec<_>>>()?
    };
    if found.is_empty() { refused(tr("There are no comments to send")) } else { Ok(found) }
}

/// `card` 是放進了哪一張核可的卡片
fn mark_sent(context: &Context, origin: &Origin, sent: &[Remark], card: Option<&str>) -> Outcome {
    context.remarks.update(|all| {
        let remarks = origin.of(all);
        for one in remarks.iter_mut().filter(|one| sent.iter().any(|done| done.id == one.id)) {
            one.state = State::Sent;
            one.card = card.map(str::to_owned);
        }
        Ok(())
    })
}

/// 給 agent 的一則：現在的行號與當時的程式碼；找不到時說一聲，不給錯的行號
fn paragraph(top: &Path, one: &Remark) -> String {
    let mut place = one.place.clone();
    let note = if place.removed {
        tr(" (removed by the change; the line number is from before it)")
    } else {
        let now = fs::read_to_string(top.join(&place.path)).unwrap_or_default();
        match place.find(&numbered(&now)) {
            Some(found) => {
                place.line = found.line;
                if found.sure { "" } else { tr(" (the same code is in several places; this is the closest one)") }
            }
            None => tr(" (this code has changed since the comment was written)"),
        }
    };
    format!("## {}{note}\n\n{}\n\n{}", place.label(), fenced(&place.code.join("\n")), one.body)
}

/// 能不能交給 agent 改：看 MR 時要是自己的，而且這個資料夾就在那個分支上，不然會改到別的程式碼
pub fn takes_agent(context: &Context, origin: &Origin) -> bool {
    let Some(version) = &origin.version else {
        return true;
    };
    let all = context.reviews.load().unwrap_or_default().requests;
    let here = |branch: &str| branch == changes::branch(root(&origin.target));
    all.get(&version.request).is_some_and(|one| one.mine && here(&one.branch))
}

/// 一次交給 session；`to` 沒給就給這個資料夾最上面的，一個都沒有就新開
pub fn send(context: &Context, origin: &Origin, only: &[String], to: Option<&str>) -> Outcome<String> {
    let found = chosen(context, origin, only)?;
    if !takes_agent(context, origin) {
        return refused(tr("An agent works on the files in this folder, and this MR is not checked out here"));
    }
    let top = root(&origin.target);
    let mut text = trn!(
        count = found.len(),
        "I looked at the changes and have {count} comment. Handle it: change the code, or say why it should stay."
            | "I looked at the changes and have {count} comments. Handle each one: change the code, or say why it should stay."
    );
    for one in &found {
        text.extend(["\n\n", &paragraph(top, one)]);
    }
    let told = if let Some(id) = to {
        let receiver = context.store.find(id)?;
        let queued = session::dispatch(context, &receiver, &text, &[])? == session::Launch::Queued;
        let note = if queued { tr(" (the agent is still running, queued behind it)") } else { "" };
        trf!("{opened} session “{title}”{note}", opened = tr_in("quick", "Sent to"), title = receiver.title, note)
    } else {
        session::deliver(context, top, tr("Comments on the changes"), &text, Receiver::Top)?
    };
    mark_sent(context, origin, &found, None)?;
    Ok(told)
}

/// 命令列給的路徑（相對目前的資料夾）換成相對 repo 的
pub fn relative(target: &Target, path: &Path) -> Outcome<String> {
    let whole = target.directory.join(path);
    let whole: PathBuf = fs::canonicalize(&whole).map_err(|error| Problem::io(tr("open"), &whole, &error))?;
    let inside = whole.strip_prefix(root(target)).ok().map(|inside| inside.to_string_lossy().into_owned());
    inside.ok_or_else(|| Problem::Refused(trf!("{path} is outside this folder", path = whole.display())))
}

#[cfg(test)]
mod tests;
