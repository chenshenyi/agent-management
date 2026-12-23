//! 逐行意見：新增、改、標成解決、送給 agent、放進核可當 review 留言。視窗與命令列都呼叫這裡。

pub mod ai;

use std::fs;
use std::path::{Path, PathBuf};
use std::slice;

use jiff::Timestamp;
use uuid::Uuid;

use super::inspect::Target;
use super::{Context, approval, plugins, session};
use crate::model::approval::Content;
use crate::model::remark::{self, Place, Remark, State};
use crate::model::session::Receiver;
use am_chat::quote::fenced;
use am_core::locale::{tr, tr_in};
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_forge::{Forge, MrState};
use am_git::{changes, sync};

fn refused<T>(reason: &str) -> Outcome<T> {
    Err(Problem::Refused(reason.to_owned()))
}

/// 意見跟著 repo（每個 worktree 各自一份）；不在 repo 裡就跟著資料夾
pub fn root(target: &Target) -> &Path {
    target.top.as_deref().unwrap_or(&target.directory)
}

pub fn list(context: &Context, target: &Target) -> Outcome<Vec<Remark>> {
    Ok(context.remarks.load()?.folders.remove(root(target)).unwrap_or_default())
}

fn numbered(text: &str) -> Vec<(usize, &str)> {
    (1..).zip(text.lines()).collect()
}

/// 檔案現在的第 `line` 到 `last` 行；`removed` 是上一個 commit 裡的行
pub fn place(target: &Target, path: &str, (line, last): (usize, usize), removed: bool) -> Outcome<Place> {
    let file = root(target).join(path);
    let text = if removed {
        let missing = || Problem::Refused(trf!("{path} is not in the last commit", path));
        am_git::file_at(root(target), "HEAD", path).ok_or_else(missing)?
    } else {
        fs::read_to_string(&file).map_err(|error| Problem::io(tr("read"), &file, &error))?
    };
    let missing = || Problem::Refused(trf!("{path} has no line {line}", path, line = last));
    Place::take(&numbered(&text), path, removed, (line, last)).ok_or_else(missing)
}

/// 那幾行現在從第幾行開始；檔案不在了或內容改掉了是 `None`
pub fn current(target: &Target, place: &Place) -> Option<usize> {
    let text = fs::read_to_string(root(target).join(&place.path)).ok()?;
    place.find(&numbered(&text)).map(|found| found.line)
}

fn new_id() -> String {
    Uuid::new_v4().simple().to_string().chars().take(8).collect()
}

pub fn add(context: &Context, target: &Target, place: Place, body: &str) -> Outcome<Remark> {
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
        created: Timestamp::now().as_second(),
    };
    let (folder, stored) = (root(target).to_path_buf(), added.clone());
    context.remarks.update(move |all| {
        all.folders.entry(folder).or_default().push(stored);
        Ok(())
    })?;
    Ok(added)
}

fn change(context: &Context, target: &Target, id: &str, change: impl FnOnce(&mut Remark)) -> Outcome {
    context.remarks.update(|all| {
        change(remark::find(all.folders.entry(root(target).to_path_buf()).or_default(), id)?);
        Ok(())
    })
}

/// 改過的要再送一次；改了 AI 建議的等於留下它
pub fn edit(context: &Context, target: &Target, id: &str, body: &str) -> Outcome {
    let body = body.trim();
    if body.is_empty() {
        return refused(tr("A comment cannot be empty"));
    }
    change(context, target, id, |one| {
        if one.body != body || one.state == State::Suggested {
            body.clone_into(&mut one.body);
            one.state = State::Open;
        }
    })
}

/// 標成解決，或拿掉標記（變回還沒送）
pub fn resolve(context: &Context, target: &Target, id: &str, resolved: bool) -> Outcome {
    change(context, target, id, |one| one.state = if resolved { State::Resolved } else { State::Open })
}

pub fn remove(context: &Context, target: &Target, id: &str) -> Outcome {
    context.remarks.update(|all| {
        let remarks = all.folders.entry(root(target).to_path_buf()).or_default();
        let found = remark::find(remarks, id)?.id.clone();
        remarks.retain(|one| one.id != found);
        Ok(())
    })
}

/// 留下或丟掉 AI 建議的；`only` 是空的就是全部。回傳幾則，已經決定過的不算
fn decide(context: &Context, target: &Target, only: &[String], keep: bool) -> Outcome<usize> {
    let mut decided = 0;
    context.remarks.update(|all| {
        let remarks = all.folders.entry(root(target).to_path_buf()).or_default();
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
pub fn accept(context: &Context, target: &Target, only: &[String]) -> Outcome<usize> {
    decide(context, target, only, true)
}

pub fn dismiss(context: &Context, target: &Target, only: &[String]) -> Outcome<usize> {
    decide(context, target, only, false)
}

/// 清掉已解決的，回傳清了幾則
pub fn clear(context: &Context, target: &Target) -> Outcome<usize> {
    let mut cleared = 0;
    context.remarks.update(|all| {
        let remarks = all.folders.entry(root(target).to_path_buf()).or_default();
        let before = remarks.len();
        remarks.retain(|one| one.state != State::Resolved);
        cleared = before.saturating_sub(remarks.len());
        Ok(())
    })?;
    Ok(cleared)
}

/// 還沒送出去的；`only` 不空時只取這幾則（送過的也可以再送）
fn chosen(context: &Context, target: &Target, only: &[String]) -> Outcome<Vec<Remark>> {
    let mut all = list(context, target)?;
    let found = if only.is_empty() {
        all.into_iter().filter(|one| one.state == State::Open).collect()
    } else {
        only.iter().map(|id| remark::find(&mut all, id).cloned()).collect::<Outcome<Vec<_>>>()?
    };
    if found.is_empty() { refused(tr("There are no comments to send")) } else { Ok(found) }
}

fn mark_sent(context: &Context, target: &Target, sent: &[Remark]) -> Outcome {
    context.remarks.update(|all| {
        let remarks = all.folders.entry(root(target).to_path_buf()).or_default();
        for one in remarks.iter_mut().filter(|one| sent.iter().any(|done| done.id == one.id)) {
            one.state = State::Sent;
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

/// 一次交給 session；`to` 沒給就給這個資料夾最上面的，一個都沒有就新開
pub fn send(context: &Context, target: &Target, only: &[String], to: Option<&str>) -> Outcome<String> {
    let found = chosen(context, target, only)?;
    let top = root(target);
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
    mark_sent(context, target, &found)?;
    Ok(told)
}

/// review 留言：在已經推上去的那一版確定找得到那幾行，就留在最後一行上，否則引用程式碼當一般留言
fn wording(top: &Path, forge: Forge, number: &str, head: Option<&str>, one: &Remark) -> Content {
    let place = &one.place;
    let pushed = head.filter(|_| forge == Forge::GitHub && !place.removed);
    let inline = pushed.and_then(|commit| {
        let text = am_git::file_at(top, commit, &place.path)?;
        let line = place.find(&numbered(&text)).filter(|found| found.sure)?.line;
        let last = line.saturating_add(place.code.len().saturating_sub(1));
        Some((commit.to_owned(), u32::try_from(last).ok()?))
    });
    let target = number.to_owned();
    match inline {
        Some((commit, last)) => Content {
            target,
            commit,
            file: place.path.clone(),
            line: Some(last),
            body: one.body.clone(),
            ..Content::default()
        },
        None => Content {
            target,
            body: format!("`{}`\n\n{}\n\n{}", place.label(), fenced(&place.code.join("\n")), one.body),
            ..Content::default()
        },
    }
}

/// 每則一張卡片放進核可，由使用者看過才送到目前分支的 MR；回傳放了幾張
pub fn review(context: &Context, target: &Target, only: &[String]) -> Outcome<usize> {
    plugins::require(context, "approval")?;
    let found = chosen(context, target, only)?;
    let Some(top) = &target.top else {
        return refused(tr("This is not a git repo"));
    };
    let branch = changes::branch(top);
    let hosts = am_forge::hosts(top).into_iter().filter(|forge| context.enabled(plugins::host(*forge)));
    let open = hosts.into_iter().find_map(|forge| {
        let one = am_forge::lookup(top, &branch, forge)?;
        matches!(one.state, MrState::Open | MrState::Draft).then_some((forge, one.number.to_string()))
    });
    let Some((forge, number)) = open else {
        return Err(Problem::Refused(trf!("{branch} has no open MR to comment on", branch)));
    };
    let kind = match forge {
        Forge::GitHub => "github:review",
        Forge::GitLab => "gitlab:mr-comment",
    };
    let head = sync::pushed(top, &branch);
    // 一張一張標：中途失敗時，放好的不會再放一次
    for one in &found {
        approval::add(context, top, kind, wording(top, forge, &number, head.as_deref(), one), None)?;
        mark_sent(context, target, slice::from_ref(one))?;
    }
    Ok(found.len())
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
