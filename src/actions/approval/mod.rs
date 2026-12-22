//! 等使用者核可的項目：agent 提出、使用者看過後核可（由本程式送出）或退回。視窗與命令列都呼叫這裡。

mod send;

use std::fs;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use uuid::Uuid;

use super::{Context, quick, session};
use crate::model::approval::kind::{self, Kind, Need};
use crate::model::approval::{Content, Item, State};
use crate::model::quick::Receiver;
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_git::changes;

/// 啟動 claude 時帶著自己的 session id，它提出的項目才知道是誰提的
pub const SESSION_ENV: &str = "AGENT_MANAGEMENT_SESSION";
/// GitHub 的上限是 65536 個字
const BODY_LIMIT: usize = 60_000;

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
    parts.extend((!one.project.is_empty()).then(|| format!("{} {}", one.project, one.issue_type)));
    parts.extend((!one.status.is_empty()).then(|| format!("→ {}", one.status)));
    if !one.branch.is_empty() {
        parts.push(trf!("push {short} to {branch}", short, branch = one.branch));
    } else if !short.is_empty() {
        parts.push(format!("commit {short}"));
    }
    parts.extend((!one.base.is_empty()).then(|| trf!("merge into {base}", base = one.base)));
    parts.extend(one.line.map(|line| format!("{}:{line}", one.file)));
    parts.extend(one.draft.then(|| tr("Draft").to_owned()));
    parts.extend(one.squash.then(|| "squash".to_owned()));
    parts.join(" · ")
}

/// Jira 的專案代號：大寫字母開頭，後面是大寫字母、數字與底線
fn is_project(text: &str) -> bool {
    text.len() > 1
        && text.starts_with(|one: char| one.is_ascii_uppercase())
        && text.chars().all(|one| one.is_ascii_uppercase() || one.is_ascii_digit() || one == '_')
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|one| one.is_ascii_digit())
}

/// commit 的完整 hash；本機沒有這個 commit（例：別人的 MR）時要直接給完整的
fn full_commit(directory: &Path, name: &str) -> Outcome<String> {
    let whole = name.len() == 40 && name.chars().all(|one| one.is_ascii_hexdigit());
    let found = am_git::commit_of(directory, name).or_else(|| whole.then(|| name.to_owned()));
    found.ok_or_else(|| Problem::Refused(trf!("No commit “{name}”; give the full 40-character hash", name)))
}

fn check_need(directory: &Path, name: &str, need: Need, content: &mut Content) -> Outcome {
    let given = |text: &str, missing: &str| {
        if text.is_empty() { refused(missing) } else { Ok(()) }
    };
    match need {
        Need::Title => given(&content.title, tr("A title is required (--title)")),
        Need::Body => given(&content.body, tr("Content is required (--body or --body-file)")),
        Need::IssueType => given(&content.issue_type, tr("The issue type is required (--type, e.g. Task)")),
        Need::Status => given(&content.status, tr("The new status is required (--status)")),
        Need::Project if is_project(&content.project) => Ok(()),
        Need::Project => refused(tr("The Jira project key is required (--project, e.g. TEAM)")),
        Need::Target if name.starts_with("jira:") => match content.target.rsplit_once('-') {
            Some((project, number)) if is_project(project) && is_number(number) => Ok(()),
            _ => refused(tr("The Jira issue key is required (--target, e.g. TEAM-12)")),
        },
        Need::Target => {
            content.target = content.target.trim_start_matches(['#', '!']).to_owned();
            if is_number(&content.target) { Ok(()) } else { refused(tr("A number is required (--target, e.g. 12)")) }
        }
        Need::Tag => {
            if content.target.is_empty() || !am_git::valid_name(directory, &content.target) {
                return refused(tr("A tag is required (--target, e.g. v1.2.0)"));
            }
            let at = if content.commit.is_empty() { "HEAD" } else { content.commit.as_str() };
            content.commit = full_commit(directory, at)?;
            Ok(())
        }
        Need::Commit => {
            given(
                &content.commit,
                tr("The commit you reviewed is required (--commit); nothing is done if there is a newer one"),
            )?;
            content.commit = full_commit(directory, &content.commit)?;
            Ok(())
        }
        Need::Branch => {
            if content.branch.is_empty() {
                content.branch = changes::branch(directory);
            }
            if content.branch.is_empty() || !am_git::branch_exists(directory, &content.branch) {
                return refused(trf!("No local branch “{branch}” (--branch)", branch = content.branch));
            }
            let at = if content.commit.is_empty() {
                format!("refs/heads/{}", content.branch)
            } else {
                content.commit.clone()
            };
            content.commit = full_commit(directory, &at)?;
            Ok(())
        }
    }
}

/// 這個分類用不到的欄位不留：卡片上寫的就是會送出的
fn only_used(name: &str, wanted: &Kind, content: Content) -> Content {
    let has = |need| wanted.needs.contains(&need);
    let keep = |used: bool, text: String| if used { text } else { String::new() };
    let inline = name == "github:review" && !content.file.is_empty();
    let opens = matches!(name, "github:pr" | "gitlab:mr");
    Content {
        target: keep(has(Need::Target) || has(Need::Tag), content.target),
        branch: keep(has(Need::Branch), content.branch),
        base: keep(opens, content.base),
        commit: keep(inline || has(Need::Commit) || has(Need::Branch) || has(Need::Tag), content.commit),
        project: keep(has(Need::Project), content.project),
        issue_type: keep(has(Need::IssueType), content.issue_type),
        status: keep(has(Need::Status), content.status),
        file: keep(inline, content.file),
        line: content.line.filter(|_| inline),
        draft: content.draft && (opens || name == "github:release"),
        squash: content.squash && has(Need::Commit),
        title: content.title,
        body: content.body,
    }
}

fn check_text(content: &Content) -> Outcome {
    if content.title.lines().count() > 1 {
        return refused(tr("The title has to be a single line"));
    }
    if content.body.chars().count() > BODY_LIMIT {
        return refused(trf!("The content is too long, at most {body_limit} characters", body_limit = BODY_LIMIT));
    }
    Ok(())
}

fn checked(directory: &Path, name: &str, mut content: Content) -> Outcome<Content> {
    let Some((service, wanted)) = kind::find(name) else {
        return refused(trf!("No category “{name}”; see all of them with `approval kinds`", name));
    };
    for text in [&mut content.title, &mut content.body, &mut content.target, &mut content.branch, &mut content.base] {
        *text = text.trim().to_owned();
    }
    for text in [&mut content.commit, &mut content.project, &mut content.issue_type, &mut content.status] {
        *text = text.trim().to_owned();
    }
    check_text(&content)?;
    if matches!(service.id, "github" | "gitlab" | "git") && am_git::toplevel(directory).is_none() {
        return refused(trf!("{directory} is not in a git repo", directory = directory.display()));
    }
    let mut content = only_used(name, wanted, content);
    for need in wanted.needs {
        check_need(directory, name, *need, &mut content)?;
    }
    if !content.base.is_empty() && !am_git::valid_name(directory, &content.base) {
        return refused(trf!("“{base}” is not a branch name (--base)", base = content.base));
    }
    if !content.file.is_empty() {
        if content.line.is_none() {
            return refused(tr("A comment on code needs a line number (--line)"));
        }
        check_need(directory, name, Need::Commit, &mut content)?;
    }
    Ok(content)
}

/// 提出一項；`session` 是提出它的 session（不認得的不記）
pub fn add(context: &Context, directory: &Path, name: &str, wording: Content, session: Option<&str>) -> Outcome<Item> {
    let directory = key(directory)?;
    let wording = checked(&directory, name, wording)?;
    let main = am_git::toplevel(&directory).and_then(|_| am_git::worktrees(&directory).ok()?.into_iter().next());
    let now = Timestamp::now().as_second();
    let item = Item {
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
    context.approvals.update(|all| {
        all.items.push(item.clone());
        Ok(())
    })?;
    Ok(item)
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
        return quick::prompt(context, &item.directory, title, &text, Receiver::New);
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
    context.approvals.update(|all| {
        if all.find(&found.id)?.state == State::Sending && found.state == State::Sending {
            return refused(tr("It is being sent; remove it once that finishes"));
        }
        all.items.retain(|one| one.id != found.id);
        Ok(())
    })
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
