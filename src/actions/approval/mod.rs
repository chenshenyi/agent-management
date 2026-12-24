//! 等使用者核可的項目：agent 提出、使用者看過後核可（由本程式送出）或退回。視窗與命令列都呼叫這裡。

mod check;
mod send;

use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use uuid::Uuid;

use super::remote::requested;
use super::{Context, remark, session};
use crate::model::approval::kind::{self, Need};
use crate::model::approval::{Content, Item, State};
use crate::model::session::Receiver;
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use check::{check_need, check_text, checked};

/// 縮圖的長邊（像素）
const THUMBNAIL: &str = "480";

fn refused<T>(reason: impl Into<String>) -> Outcome<T> {
    Err(Problem::Refused(reason.into()))
}

fn key(directory: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))
}

/// 分類的全名換成給人看的，例：`GitHub · 開 PR`
pub fn label(name: &str) -> String {
    kind::find(name).map_or_else(|| name.to_owned(), |(service, kind)| format!("{} · {}", service.label, kind.label))
}

/// 標題與內容之外會影響送出結果的事，一行
pub fn facts(item: &Item) -> String {
    let one = &item.content;
    let short: String = one.commit.chars().take(7).collect();
    let sigil = match item.kind.as_str() {
        "github:release" => "",
        name if name.starts_with("github:") => "#",
        name if name.starts_with("gitlab:") && name.contains(":issue") => "#",
        name if name.starts_with("gitlab:") => "!",
        _ => "",
    };
    let mut parts = Vec::new();
    parts.extend((!one.target.is_empty()).then(|| format!("{sigil}{}", one.target)));
    parts.extend(one.verdict.map(|verdict| verdict.label().to_owned()));
    parts.extend((!one.project.is_empty()).then(|| format!("{} {}", one.project, one.issue_type)));
    parts.extend((!one.status.is_empty()).then(|| format!("→ {}", one.status)));
    if !one.branch.is_empty() {
        parts.push(trf!("push {short} to {branch}", short, branch = one.branch));
    } else if !short.is_empty() {
        parts.push(format!("commit {short}"));
    }
    parts.extend((!one.base.is_empty()).then(|| trf!("merge into {base}", base = one.base)));
    parts.extend(one.line.map(|line| format!("{}:{line}", one.file)));
    if !one.comments.is_empty() {
        parts.push(trn!(count = one.comments.len(), "{count} comment on the code" | "{count} comments on the code"));
    }
    parts.extend((!one.repository.is_empty()).then(|| one.repository.clone()));
    parts.extend(one.draft.then(|| tr("Draft").to_owned()));
    parts.extend(one.squash.then(|| "squash".to_owned()));
    parts.join(" · ")
}

/// 提出一項；`session` 是提出它的 session（不認得的不記）
pub fn add(context: &Context, directory: &Path, name: &str, wording: Content, session: Option<&str>) -> Outcome<Item> {
    let directory = key(directory)?;
    let wording = checked(&directory, name, wording)?;
    let main = am_git::toplevel(&directory).and_then(|_| am_git::worktrees(&directory).ok()?.into_iter().next());
    let now = Timestamp::now().as_second();
    let mut item = Item {
        id: Uuid::new_v4().simple().to_string().chars().take(8).collect(),
        kind: name.to_owned(),
        repository: main.map(|one| one.path).filter(|one| !directory.starts_with(one)),
        session: session.and_then(|id| context.store.get(id).ok().flatten()).map(|one| one.id),
        directory,
        content: wording,
        created: now,
        changed: now,
        ..Item::default()
    };
    let saved = attach(context, &mut item).and_then(|()| {
        context.approvals.update(|all| {
            all.items.push(item.clone());
            Ok(())
        })
    });
    if saved.is_err() {
        drop(fs::remove_dir_all(context.approvals.image_folder(&item.id)));
    }
    saved.map(|()| item)
}

/// 把附的圖片複製到本程式的資料位置，內容換成檔名；另外做一張縮圖給卡片畫
fn attach(context: &Context, item: &mut Item) -> Outcome {
    if item.content.images.is_empty() {
        return Ok(());
    }
    let folder = context.approvals.image_folder(&item.id);
    fs::create_dir_all(&folder).map_err(|error| Problem::io(tr("create"), &folder, &error))?;
    for (number, file) in item.content.images.iter_mut().enumerate() {
        let source = PathBuf::from(file.as_str());
        let bytes = fs::read(&source).map_err(|error| Problem::io(tr("read"), &source, &error))?;
        let extension = check::image_extension(&bytes).unwrap_or("png");
        let name = format!("{}.{extension}", number.saturating_add(1));
        let copy = folder.join(&name);
        fs::write(&copy, bytes).map_err(|error| Problem::io(tr("write"), &copy, &error))?;
        let mut shrink = paths::command("sips");
        shrink.args(["-s", "format", "png", "-Z", THUMBNAIL]).arg(&copy).arg("--out").arg(thumbnail(&copy));
        // 做不出縮圖時卡片畫原圖
        drop(am_forge::execute(shrink, None));
        *file = name;
    }
    Ok(())
}

/// 圖片的縮圖放在旁邊
pub fn thumbnail(image: &Path) -> PathBuf {
    image.with_extension("thumbnail.png")
}

/// `directory` 看得到的，新的在前；不給是全部
pub fn list(context: &Context, directory: Option<&Path>) -> Outcome<Vec<Item>> {
    let directory = directory.map(key).transpose()?;
    let now = Timestamp::now().as_second();
    let mut found = context.approvals.load()?.items;
    found.retain(|one| directory.as_ref().is_none_or(|directory| one.shown_in(directory)));
    for one in &mut found {
        one.settle(now);
    }
    found.reverse();
    Ok(found)
}

pub fn get(context: &Context, id: &str) -> Outcome<Item> {
    let mut all = context.approvals.load()?;
    let found = all.find(id)?;
    found.settle(Timestamp::now().as_second());
    Ok(found.clone())
}

/// 改一個還等著核可的；其他狀態拒絕。在檔案鎖裡檢查，兩邊同時按也只有一邊成功
fn change(context: &Context, id: &str, apply: impl FnOnce(&mut Item)) -> Outcome<Item> {
    let mut saved = Item::default();
    context.approvals.update(|all| {
        let now = Timestamp::now().as_second();
        let found = all.find(id)?;
        found.settle(now);
        if !found.state.waiting() {
            return refused(trf!("This item is {state} and can no longer be changed", state = found.state.label()));
        }
        apply(found);
        found.changed = now;
        saved = found.clone();
        Ok(())
    })?;
    Ok(saved)
}

/// 標成送出中；之後一定要接 [`finish`]
pub fn begin(context: &Context, id: &str) -> Outcome<Item> {
    change(context, id, |item| {
        item.state = State::Sending;
        item.note.clear();
    })
}

/// 核可的提案交給 agent：提出它的 session 還在就接著做，不然新開一個
fn hand_over(context: &Context, item: &Item) -> Outcome<String> {
    let Content { title, body, .. } = &item.content;
    let text = trf!("The user approved this proposal. Please start working on it.\n\n# {title}\n\n{body}", title, body);
    let Some(origin) = origin(context, item)? else {
        return session::deliver(context, &item.directory, title, &text, Receiver::New);
    };
    let launch = session::dispatch(context, &origin, &text, &[])?;
    let queued = if launch == session::Launch::Queued { tr(" (still running, queued behind it)") } else { "" };
    Ok(trf!("Handed to session “{title}”{queued}", title = origin.title, queued))
}

fn origin(context: &Context, item: &Item) -> Outcome<Option<Session>> {
    item.session.as_ref().map_or(Ok(None), |id| context.store.get(id))
}

/// 照內容送出並記下結果；要一段時間，在背景執行緒叫
pub fn finish(context: &Context, item: &Item) -> Outcome<Item> {
    let outcome = match item.kind.split_once(':') {
        Some(("acceptance", _)) => Ok(tr("Accepted").to_owned()),
        Some(("proposal", _)) => hand_over(context, item),
        _ => send::send(item),
    };
    let mut saved = item.clone();
    saved.changed = Timestamp::now().as_second();
    match outcome {
        Ok(output) => {
            requested::sent(context, item);
            saved.state = State::Done;
            saved.url = send::url_in(&output);
            output
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or_else(|| tr("Sent"))
                .clone_into(&mut saved.note);
        }
        Err(problem) => {
            saved.state = State::Failed;
            saved.note = problem.to_string();
        }
    }
    context.approvals.update(|all| {
        *all.find(&item.id)? = saved.clone();
        Ok(())
    })?;
    Ok(saved)
}

/// 退回；有寫原因就交給提出它的 session（會讓 agent 接著做）。回傳給使用者看的一句話
pub fn reject(context: &Context, id: &str, reason: &str) -> Outcome<String> {
    let reason = reason.trim();
    let item = change(context, id, |item| {
        item.state = State::Rejected;
        reason.clone_into(&mut item.note);
    })?;
    remark::reopen(context, &item.id)?;
    if reason.is_empty() {
        return Ok(tr("Sent back").to_owned());
    }
    let Some(origin) = origin(context, &item)? else {
        return Ok(tr("Sent back. The session that proposed it is gone, so the reason is only kept here").to_owned());
    };
    let text = trf!(
        "The user sent back your “{title}” ({kind}, id {id}). Reason:\n\n{reason}\n\nIf it is still needed, fix it and propose it again.",
        title = item.content.title,
        kind = label(&item.kind),
        id = item.id,
        reason
    );
    Ok(match session::dispatch(context, &origin, &text, &[]) {
        Ok(_) => trf!("Sent back; the reason went to session “{title}”", title = origin.title),
        Err(problem) => {
            trf!("Sent back, but the reason did not reach session “{title}”: {problem}", title = origin.title, problem)
        }
    })
}

/// 使用者核可前自己改字
pub fn edit(context: &Context, id: &str, title: Option<&str>, body: Option<&str>) -> Outcome<Item> {
    let current = get(context, id)?;
    let mut wording = current.content;
    wording.title = title.map_or(wording.title, |one| one.trim().to_owned());
    wording.body = body.map_or(wording.body, |one| one.trim().to_owned());
    check_text(&wording)?;
    let needs = kind::find(&current.kind).map_or(&[][..], |(_, kind)| kind.needs);
    for need in needs.iter().filter(|need| matches!(need, Need::Title | Need::Body)) {
        check_need(&current.directory, &current.kind, *need, &mut wording)?;
    }
    change(context, &current.id, |item| {
        item.content.title = wording.title;
        item.content.body = wording.body;
    })
}

/// 從清單拿掉（agent 收回自己提的也用這個）；送出中的不行
pub fn remove(context: &Context, id: &str) -> Outcome {
    let found = get(context, id)?;
    let mut unsent = false;
    context.approvals.update(|all| {
        // 看鎖裡的狀態：讀到之後可能剛好送完，那時意見不能變回還沒送
        let state = all.find(&found.id)?.state;
        if state == State::Sending && found.state == State::Sending {
            return refused(tr("It is being sent; remove it once that finishes"));
        }
        unsent = state.waiting();
        all.items.retain(|one| one.id != found.id);
        Ok(())
    })?;
    // 沒送出去的 review：裡面的意見變回還沒送
    if unsent { remark::reopen(context, &found.id) } else { Ok(()) }
}

/// 拿掉 `directory` 看得到的已處理項目，回傳幾個
pub fn clear(context: &Context, directory: &Path) -> Outcome<usize> {
    let directory = key(directory)?;
    let mut count = 0;
    context.approvals.update(|all| {
        let before = all.items.len();
        all.items.retain(|one| !(one.state.handled() && one.shown_in(&directory)));
        count = before.saturating_sub(all.items.len());
        Ok(())
    })?;
    Ok(count)
}

#[cfg(test)]
mod tests;
