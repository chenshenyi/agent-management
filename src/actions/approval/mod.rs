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
use am_core::problem::{Outcome, Problem};
use am_git::changes;

/// 啟動 claude 時帶著自己的 session id，它提出的項目才知道是誰提的
pub const SESSION_ENV: &str = "AGENT_MANAGEMENT_SESSION";
/// GitHub 的上限是 65536 個字
const BODY_LIMIT: usize = 60_000;

fn refused<T>(reason: impl Into<String>) -> Outcome<T> {
    Err(Problem::Refused(reason.into()))
}

fn key(directory: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(directory).map_err(|error| Problem::io("開啟", directory, &error))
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
        parts.push(format!("推送 {short} 到 {}", one.branch));
    } else if !short.is_empty() {
        parts.push(format!("commit {short}"));
    }
    parts.extend((!one.base.is_empty()).then(|| format!("合併進 {}", one.base)));
    parts.extend(one.line.map(|line| format!("{}:{line}", one.file)));
    parts.extend(one.draft.then(|| "草稿".to_owned()));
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
    found.ok_or_else(|| Problem::Refused(format!("找不到 commit「{name}」，給完整的 40 個字")))
}

fn check_need(directory: &Path, name: &str, need: Need, content: &mut Content) -> Outcome {
    let given = |text: &str, missing: &str| {
        if text.is_empty() { refused(missing) } else { Ok(()) }
    };
    match need {
        Need::Title => given(&content.title, "要給標題（--title）"),
        Need::Body => given(&content.body, "要給內容（--body 或 --body-file）"),
        Need::IssueType => given(&content.issue_type, "要給單的類型（--type，例：Task）"),
        Need::Status => given(&content.status, "要給新的狀態（--status）"),
        Need::Project if is_project(&content.project) => Ok(()),
        Need::Project => refused("要給 Jira 專案代號（--project，例：TEAM）"),
        Need::Target if name.starts_with("jira:") => match content.target.rsplit_once('-') {
            Some((project, number)) if is_project(project) && is_number(number) => Ok(()),
            _ => refused("要給 Jira 單號（--target，例：TEAM-12）"),
        },
        Need::Target => {
            content.target = content.target.trim_start_matches(['#', '!']).to_owned();
            if is_number(&content.target) { Ok(()) } else { refused("要給號碼（--target，例：12）") }
        }
        Need::Tag => {
            if content.target.is_empty() || !am_git::valid_name(directory, &content.target) {
                return refused("要給 tag（--target，例：v1.2.0）");
            }
            let at = if content.commit.is_empty() { "HEAD" } else { content.commit.as_str() };
            content.commit = full_commit(directory, at)?;
            Ok(())
        }
        Need::Commit => {
            given(&content.commit, "要給看過的那個 commit（--commit），之後又有新的就不會做")?;
            content.commit = full_commit(directory, &content.commit)?;
            Ok(())
        }
        Need::Branch => {
            if content.branch.is_empty() {
                content.branch = changes::branch(directory);
            }
            if content.branch.is_empty() || !am_git::branch_exists(directory, &content.branch) {
                return refused(format!("沒有本機分支「{}」（--branch）", content.branch));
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
        return refused("標題只能有一行");
    }
    if content.body.chars().count() > BODY_LIMIT {
        return refused(format!("內容太長，最多 {BODY_LIMIT} 個字"));
    }
    Ok(())
}

fn checked(directory: &Path, name: &str, mut content: Content) -> Outcome<Content> {
    let Some((service, wanted)) = kind::find(name) else {
        return refused(format!("沒有「{name}」這個分類，用 `approval kinds` 看全部"));
    };
    for text in [&mut content.title, &mut content.body, &mut content.target, &mut content.branch, &mut content.base] {
        *text = text.trim().to_owned();
    }
    for text in [&mut content.commit, &mut content.project, &mut content.issue_type, &mut content.status] {
        *text = text.trim().to_owned();
    }
    check_text(&content)?;
    if matches!(service.id, "github" | "gitlab" | "git") && am_git::toplevel(directory).is_none() {
        return refused(format!("{} 不在 git repo 裡", directory.display()));
    }
    let mut content = only_used(name, wanted, content);
    for need in wanted.needs {
        check_need(directory, name, *need, &mut content)?;
    }
    if !content.base.is_empty() && !am_git::valid_name(directory, &content.base) {
        return refused(format!("「{}」不是分支名稱（--base）", content.base));
    }
    if !content.file.is_empty() {
        if content.line.is_none() {
            return refused("留在程式碼上的留言要給行號（--line）");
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
            return refused(format!("這一項{}，不能再改", found.state.label()));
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
    let text = format!("使用者核可了這個提案，請開始做。\n\n# {title}\n\n{body}");
    let Some(origin) = origin(context, item)? else {
        return quick::prompt(context, &item.directory, title, &text, Receiver::New);
    };
    let launch = session::dispatch(context, &origin, &text, &[])?;
    let queued = if launch == session::Launch::Queued { "（還在跑，排在後面）" } else { "" };
    Ok(format!("已交給 session「{}」{queued}", origin.title))
}

fn origin(context: &Context, item: &Item) -> Outcome<Option<Session>> {
    item.session.as_ref().map_or(Ok(None), |id| context.store.get(id))
}

/// 照內容送出並記下結果；要一段時間，在背景執行緒叫
pub fn finish(context: &Context, item: &Item) -> Outcome<Item> {
    let outcome = match item.kind.split_once(':') {
        Some(("acceptance", _)) => Ok("驗收通過".to_owned()),
        Some(("proposal", _)) => hand_over(context, item),
        _ => send::send(item),
    };
    let mut saved = item.clone();
    saved.changed = Timestamp::now().as_second();
    match outcome {
        Ok(output) => {
            saved.state = State::Done;
            saved.url = send::url_in(&output);
            output.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("已送出").clone_into(&mut saved.note);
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
        return Ok("已退回".to_owned());
    }
    let Some(origin) = origin(context, &item)? else {
        return Ok("已退回；提出它的 session 不在了，原因只記在這裡".to_owned());
    };
    let text = format!(
        "使用者退回了你提的「{}」（{}，代號 {}）。原因：\n\n{reason}\n\n需要的話改好再提一次。",
        item.content.title,
        label(&item.kind),
        item.id
    );
    Ok(match session::dispatch(context, &origin, &text, &[]) {
        Ok(_) => format!("已退回，原因交給 session「{}」", origin.title),
        Err(problem) => format!("已退回，但原因沒交給 session「{}」：{problem}", origin.title),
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
            return refused("正在送出，等它結束再移除");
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
