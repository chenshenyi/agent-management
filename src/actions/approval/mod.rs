//! 等使用者核可的項目：agent 提出、使用者看過後核可（由本程式送出）或退回。視窗與命令列都呼叫這裡。

mod acceptance;
mod check;
mod direct;
mod parts;
mod reply;
mod run;
mod send;

use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use uuid::Uuid;

use super::remote::requested;
use super::{Context, remark, session};
use crate::model::approval::edit::Edit;
use crate::model::approval::kind::{self, Need};
use crate::model::approval::reply::{CHECKLIST, Reply, is_question, stays_here};
use crate::model::approval::{Content, Item, State};
use crate::model::session::Receiver;
use crate::model::session::Session;
use acceptance::attach;
pub use acceptance::{PLUGIN as ACCEPTANCE, REAL_DEVICE, is_acceptance, thumbnail};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
pub use check::files::attach as attach_files;
use check::{check_need, check_text, checked};
pub use direct::send_now;
pub use parts::{ask, check, pause, resume};
pub use reply::{answer, orphaned, result};
pub(super) use run::ran;
pub use run::{card_of, last_run, run};
pub use send::{blocked, requires};

fn refused<T>(reason: impl Into<String>) -> Outcome<T> {
    Err(Problem::Refused(reason.into()))
}

fn key(directory: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))
}

/// 分類的全名換成給人看的，例：`GitHub · 開 PR`
pub fn label(name: &str) -> String {
    let Some((service, kind)) = kind::find(name) else {
        return name.to_owned();
    };
    if service.label == kind.label {
        service.label.tr().to_owned()
    } else {
        format!("{} · {}", service.label, kind.label)
    }
}

/// 標籤，與標題、內容之外會影響送出結果的事，一行
pub fn facts(item: &Item) -> String {
    let one = &item.content;
    let short: String = one.commit.chars().take(7).collect();
    let sigil = match item.kind.as_str() {
        name if name.contains(":release") => "",
        name if name.starts_with("github:") => "#",
        name if name.starts_with("gitlab:") && name.contains(":issue") => "#",
        name if kind::is_pipeline(name) => "#",
        name if name.starts_with("gitlab:") => "!",
        _ => "",
    };
    let mut parts: Vec<String> = one.tags.iter().map(|tag| format!("#{tag}")).collect();
    let several = one.multi && item.kind != CHECKLIST;
    parts.extend(several.then(|| tr("Any number can be chosen").to_owned()));
    if !one.parts.is_empty() {
        parts.push(trf!("{done} of {total} done", done = item.answered(), total = one.parts.len()));
    }
    // 里程碑的代號對使用者沒有意義（GitLab 是全站的 id），標題就是它的名稱
    let numbered = !item.kind.contains(":milestone");
    parts.extend((!one.target.is_empty() && one.quick.is_none() && numbered).then(|| {
        let real = item.kind == REAL_DEVICE;
        if real { trf!("Open: {how}", how = one.target) } else { format!("{sigil}{}", one.target) }
    }));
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
    parts.extend((!one.labels.is_empty()).then(|| trf!("labels: {labels}", labels = one.labels.join(tr(", ")))));
    parts.extend((!one.milestone.is_empty()).then(|| trf!("milestone: {name}", name = one.milestone)));
    parts.extend(one.edit.iter().flat_map(Edit::lines));
    parts.extend((!one.due.is_empty()).then(|| trf!("due {date}", date = one.due)));
    if !one.comments.is_empty() {
        parts.push(trn!(count = one.comments.len(), "{count} comment on the code" | "{count} comments on the code"));
    }
    parts.extend((!one.repository.is_empty()).then(|| one.repository.clone()));
    parts.extend(one.draft.then(|| tr("Draft").to_owned()));
    parts.extend(one.way().map(|way| way.label().to_owned()));
    parts.extend(
        one.delete_branch.map(|delete| if delete { tr("delete the branch") } else { tr("keep the branch") }.to_owned()),
    );
    parts.extend(
        (item.kind == "github:auto-merge").then(|| tr("commits pushed before it merges are merged too").to_owned()),
    );
    parts.join(" · ")
}

/// 還沒回答的那一張換成 `item`；已經回答過的不行，拒絕的原因裡帶著回答。沒通過的驗收修好後可以重開
fn replace(old: &mut Item, item: &mut Item) -> Outcome {
    old.settle(item.created);
    let service = |kind: &str| kind.split_once(':').map(|(service, _)| service.to_owned());
    if service(&old.kind) != service(&item.kind) || !stays_here(&old.kind) {
        return refused(tr("Only a question, acceptance or proposal can be replaced, by one of the same category"));
    }
    let again = is_acceptance(&old.kind) && old.state == State::Rejected && old.replaced_by.is_none();
    if !old.state.waiting() && !again {
        return refused(trf!("{id} was already handled:\n{answer}", id = old.id, answer = reply::summary(old)));
    }
    parts::carry(old, item);
    if !again {
        old.state = State::Replaced;
        old.paused = None;
    }
    old.changed = item.created;
    old.replaced_by = Some(item.id.clone());
    item.replaces = Some(old.id.clone());
    Ok(())
}

/// 提出一項；`session` 是提出它的 session（不認得的不記）
pub fn add(context: &Context, directory: &Path, name: &str, wording: Content, session: Option<&str>) -> Outcome<Item> {
    add_replacing(context, directory, name, wording, session, None)
}

/// 同 [`add`]；`replaces` 是它取代的那一張
pub fn add_replacing(
    context: &Context,
    directory: &Path,
    name: &str,
    wording: Content,
    session: Option<&str>,
    replaces: Option<&str>,
) -> Outcome<Item> {
    let mut item = prepared(context, directory, name, wording, session)?;
    let saved = attach(context, &mut item).and_then(|()| {
        context.approvals.update(|all| {
            if let Some(old) = replaces {
                replace(all.find(old)?, &mut item)?;
            }
            all.items.push(item.clone());
            Ok(())
        })
    });
    if saved.is_err() {
        drop(fs::remove_dir_all(context.approvals.image_folder(&item.id)));
    }
    saved.map(|()| item)
}

/// 檢查過、還沒存的一項
fn prepared(context: &Context, directory: &Path, name: &str, wording: Content, session: Option<&str>) -> Outcome<Item> {
    let name = &kind::full_name(name);
    acceptance::require(context, name)?;
    let directory = key(directory)?;
    let wording = checked(&directory, name, wording)?;
    let main = am_git::toplevel(&directory).and_then(|_| am_git::worktrees(&directory).ok()?.into_iter().next());
    let now = Timestamp::now().as_second();
    Ok(Item {
        id: Uuid::new_v4().simple().to_string().chars().take(8).collect(),
        kind: name.to_owned(),
        repository: main.map(|one| one.path).filter(|one| !directory.starts_with(one)),
        session: session.and_then(|id| context.store.get(id).ok().flatten()).map(|one| one.id),
        directory,
        content: wording,
        created: now,
        changed: now,
        ..Item::default()
    })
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

/// 改一個還沒處理的；其他狀態拒絕。在檔案鎖裡檢查，兩邊同時按也只有一邊成功。`apply` 另外拿到現在的時間
fn update(context: &Context, id: &str, apply: impl FnOnce(&mut Item, i64) -> Outcome) -> Outcome<Item> {
    let mut saved = Item::default();
    context.approvals.update(|all| {
        let now = Timestamp::now().as_second();
        let found = all.find(id)?;
        found.settle(now);
        if !found.state.waiting() {
            return refused(trf!("This item is {state} and can no longer be changed", state = found.state.label()));
        }
        apply(found, now)?;
        saved = found.clone();
        Ok(())
    })?;
    Ok(saved)
}

/// 同 [`update`]，並記下時間：等著的事重新通知一次
fn change(context: &Context, id: &str, apply: impl FnOnce(&mut Item)) -> Outcome<Item> {
    update(context, id, |item, now| {
        apply(item);
        item.changed = now;
        Ok(())
    })
}

/// 核可：標成送出中；之後一定要接 [`finish`]
pub fn begin(context: &Context, id: &str) -> Outcome<Item> {
    let kind = get(context, id)?.kind;
    if is_question(&kind) {
        return refused(tr("A question needs an answer, not an approval"));
    }
    if is_acceptance(&kind) {
        return answer(context, id, Reply::default());
    }
    begin_with(context, id, None)
}

fn begin_with(context: &Context, id: &str, reply: Option<Reply>) -> Outcome<Item> {
    change(context, id, |item| {
        item.state = State::Sending;
        item.note.clear();
        item.paused = None;
        item.reply = reply;
    })
}

/// 核可的提案交給 agent：提出它的 session 還在就接著做，不然新開一個
fn hand_over(context: &Context, item: &Item) -> Outcome<String> {
    let Content { title, body, .. } = &item.content;
    let text = trf!("The user approved this proposal. Please start working on it.\n\n# {title}\n\n{body}", title, body);
    let Some(origin) = origin(context, item)? else {
        return session::deliver(context, &item.directory, title, &text, &Receiver::New);
    };
    session::deliver_to(context, &origin, &text)
}

fn origin(context: &Context, item: &Item) -> Outcome<Option<Session>> {
    item.session.as_ref().map_or(Ok(None), |id| context.store.get(id))
}

/// 照內容送出並記下結果；要一段時間，在背景執行緒叫
pub fn finish(context: &Context, item: &Item) -> Outcome<Item> {
    let outcome = match item.kind.split_once(':') {
        Some(("acceptance" | "question", _)) => reply::tell(context, item),
        Some(("proposal", _)) => hand_over(context, item),
        _ => send::send(context, item),
    };
    let mut saved = item.clone();
    saved.changed = Timestamp::now().as_second();
    match outcome {
        Ok(output) => {
            requested::sent(context, item);
            // 記不下來只是畫面晚一點才跟上
            drop(remark::edited(context, item));
            let failed = item.reply.as_ref().is_some_and(Reply::failed);
            saved.state = if failed { State::Rejected } else { State::Done };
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

/// 驗收沒通過：沒寫原因也要告訴 agent，它才不會一直等
fn fail(context: &Context, item: &Item, reason: &str, new_session: bool) -> Outcome<String> {
    let text = reply::not_passed(item, reason);
    match reply::hand(context, item, &text, new_session) {
        Ok(Some(told)) => Ok(format!("{} · {told}", tr("Sent back"))),
        Ok(None) => Ok(tr("Sent back. No session is there to take it, so the reason is only kept here").to_owned()),
        Err(problem) => {
            // 沒交到就放回清單，使用者可以再按一次
            context.approvals.update(|all| {
                let found = all.find(&item.id)?;
                found.state = State::Pending;
                found.note = problem.to_string();
                let reply = found.reply.get_or_insert_default();
                item.note.clone_into(&mut reply.comment);
                reply.new_session = new_session;
                Ok(())
            })?;
            Err(problem)
        }
    }
}

/// 退回；驗收與有寫原因的會交給提出它的 session（會讓 agent 接著做）。`new_session` 只有驗收用得到：
/// 提出它的 session 不在時新開一個。回傳給使用者看的一句話
pub fn reject(context: &Context, id: &str, reason: &str, new_session: bool) -> Outcome<String> {
    let reason = reason.trim();
    let item = change(context, id, |item| {
        item.state = State::Rejected;
        item.paused = None;
        reason.clone_into(&mut item.note);
    })?;
    remark::reopen(context, &item.id)?;
    if is_acceptance(&item.kind) {
        return fail(context, &item, reason, new_session);
    }
    if reason.is_empty() {
        return Ok(tr("Sent back").to_owned());
    }
    if item.session.is_none() {
        return Ok(tr("Sent back. No session proposed it, so the reason is only kept here").to_owned());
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
        Ok(launch) => {
            let told = trf!("Sent back; the reason went to session “{title}”", title = origin.title);
            format!("{told}{}", launch.note())
        }
        Err(problem) => {
            trf!("Sent back, but the reason did not reach session “{title}”: {problem}", title = origin.title, problem)
        }
    })
}

/// 使用者核可前自己改字
pub fn edit(context: &Context, id: &str, title: Option<&str>, body: Option<&str>) -> Outcome<Item> {
    let current = get(context, id)?;
    if current.content.quick.is_some() {
        return refused(tr("The card says what will run; change the quick command and propose it again"));
    }
    let mut wording = current.content;
    wording.title = title.map_or(wording.title, |one| one.trim().to_owned());
    wording.body = body.map_or(wording.body, |one| one.trim().to_owned());
    check_text(&current.kind, &wording)?;
    let needs = kind::find(&current.kind).map_or(&[][..], |(_, kind)| kind.needs);
    for need in needs.iter().filter(|need| matches!(need, Need::Title | Need::Body)) {
        check_need(&current.directory, &current.kind, *need, &mut wording)?;
    }
    change(context, &current.id, |item| {
        item.content.title = wording.title;
        item.content.body = wording.body;
    })
}

/// 不必再問了：提出它的 agent 自己結案，留在清單的紀錄裡並寫著原因。使用者回答過的不能再改
pub fn resolve(context: &Context, id: &str, note: &str) -> Outcome<Item> {
    let note = note.trim();
    if note.is_empty() {
        return refused(tr("Say why it is no longer needed (--note)"));
    }
    let item = change(context, id, |item| {
        item.state = State::Resolved;
        item.paused = None;
        note.clone_into(&mut item.note);
    })?;
    // 沒送出去的 review：裡面的意見變回還沒送
    remark::reopen(context, &item.id)?;
    Ok(item)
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
    run::forget(context, &found.id)?;
    // 沒送出去的 review：裡面的意見變回還沒送
    if unsent { remark::reopen(context, &found.id) } else { Ok(()) }
}

/// 拿掉 `directory` 看得到的已處理項目，回傳幾個
pub fn clear(context: &Context, directory: &Path) -> Outcome<usize> {
    let directory = key(directory)?;
    let mut gone = Vec::new();
    context.approvals.update(|all| {
        let cleared = |one: &Item| one.state.handled() && one.shown_in(&directory);
        gone = all.items.iter().filter(|one| cleared(one)).map(|one| one.id.clone()).collect();
        all.items.retain(|one| !cleared(one));
        Ok(())
    })?;
    for id in &gone {
        run::forget(context, id)?;
    }
    Ok(gone.len())
}

#[cfg(test)]
mod tests;
