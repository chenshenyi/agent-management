//! 提出一項之前的檢查：這個分類要的都有、用不到的不留，送出時才不會失敗或多送。

use std::collections::BTreeMap;
use std::iter;
use std::path::Path;

use jiff::civil::Date;

use super::acceptance::{check_device_target, checked_images, is_acceptance};
use super::refused;
use crate::actions::worktree::device::card_platform;
use crate::model::approval::edit::Edit;
use crate::model::approval::kind::{self, Kind, MergeWay, Need};
use crate::model::approval::reply::{CHECKLIST, QUESTION, is_question, stays_here};
use crate::model::approval::{Content, Verdict};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_git::changes;

/// GitHub 的上限是 65536 個字
const BODY_LIMIT: usize = 60_000;
/// 一張提問最多幾個選項
const OPTION_COUNT: usize = 20;
/// 一張卡片最多幾個子項目或小題
const PART_COUNT: usize = 30;
/// 一張卡片最多幾個標籤、每個最多幾個字
const TAG_COUNT: usize = 5;
const TAG_LENGTH: usize = 30;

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

/// 標籤的名稱要合法；沒指定 commit 就是這個標籤指到的，還沒有這個標籤是現在這個
fn tag(directory: &Path, content: &mut Content) -> Outcome {
    if content.target.is_empty() || !am_git::valid_name(directory, &content.target) {
        return refused(tr("A tag is required (--target, e.g. v1.2.0)"));
    }
    let named = format!("refs/tags/{}", content.target);
    let at = match content.commit.as_str() {
        "" if am_git::commit_of(directory, &named).is_some() => named.as_str(),
        "" => "HEAD",
        given => given,
    };
    content.commit = full_commit(directory, at)?;
    Ok(())
}

/// 要請誰 review；GitHub 的團隊寫成 `org/team`，其他跟 [`edit`] 裡的帳號一樣
fn reviewers(kind: &str, edit: &mut Edit) -> Outcome {
    for person in edit.add_reviewers.iter_mut().chain(edit.remove_reviewers.iter_mut()) {
        *person = person.trim().to_owned();
        let parts = person.split('/').count();
        let team = kind.starts_with("github:") && parts == 2;
        if !(parts == 1 || team) || person.split('/').any(|part| !is_account(part)) {
            return refused(tr("Write the user name alone, e.g. octocat"));
        }
    }
    let both = edit.add_reviewers.iter().find(|one| edit.remove_reviewers.contains(one));
    both.map_or(Ok(()), |name| refused(trf!("“{name}” cannot be both added and removed", name)))
}

/// `glab` 把開頭的 `+`、`-`、`!` 當成加或拿掉，`gh` 有 `@me` 這種代稱：寫的是誰就是誰
fn is_account(name: &str) -> bool {
    let strange = |one: char| one.is_whitespace() || matches!(one, ',' | '@');
    !name.is_empty() && !name.contains(strange) && !name.starts_with(['+', '-', '!'])
}

/// 改 issue 或 MR 的內容：名稱合法、沒有又加又拿掉的，而且真的有改
fn edit(kind: &str, edit: &mut Edit) -> Outcome {
    reviewers(kind, edit)?;
    if let Some(title) = &mut edit.title {
        *title = title.trim().to_owned();
        if title.is_empty() || title.lines().count() != 1 {
            return refused(tr("The title has to be a single line"));
        }
    }
    let Edit { add_labels, remove_labels, assign, unassign, milestone, .. } = &mut *edit;
    for label in add_labels.iter_mut().chain(remove_labels.iter_mut()) {
        check_label(label)?;
    }
    for person in assign.iter_mut().chain(unassign.iter_mut()) {
        *person = person.trim().to_owned();
        if !is_account(person) {
            return refused(tr("Write the user name alone, e.g. octocat"));
        }
    }
    if let Some(name) = milestone {
        *name = name.trim().to_owned();
        if name.lines().count() > 1 {
            return refused(tr("The name of the milestone has to be a single line (--milestone)"));
        }
    }
    let both = add_labels.iter().find(|one| remove_labels.contains(one));
    if let Some(name) = both.or_else(|| assign.iter().find(|one| unassign.contains(one))) {
        return refused(trf!("“{name}” cannot be both added and removed", name));
    }
    if edit.is_empty() {
        return refused(tr("Say what to change with `issue edit` or `mr edit`"));
    }
    Ok(())
}

pub fn check_need(directory: &Path, name: &str, need: Need, content: &mut Content) -> Outcome {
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
        Need::Verdict => match content.verdict {
            None => refused(tr("A verdict is required (--verdict comment, approve or request-changes)")),
            Some(Verdict::Approve) => Ok(()),
            // GitHub 規定這兩種一定要有總評
            Some(_) => given(&content.body, tr("Content is required (--body or --body-file)")),
        },
        Need::Comment if !content.comment.is_empty() && !content.before.is_empty() => Ok(()),
        Need::Comment if name.ends_with(":issue-comment-edit") => {
            refused(tr("Use `issue edit-comment` to propose a change to one of your comments"))
        }
        Need::Comment => refused(tr("Use `review edit-comment` to propose a change to one of your comments")),
        Need::Edit => edit(name, content.edit.get_or_insert_default()),
        Need::Thread if !content.comment.is_empty() => Ok(()),
        Need::Thread => refused(tr("Use `mr reply` or `mr resolve` to say which conversation")),
        Need::Quick if content.quick.is_some() && !content.target.is_empty() => Ok(()),
        Need::Quick => refused(tr("Use `quick launch` to propose running a schedule while the window is closed")),
        Need::HowToOpen if content.target.lines().count() == 1 => Ok(()),
        Need::HowToOpen => refused(tr("Say how to open it on the device, in one line (--target)")),
        Need::Tag => tag(directory, content),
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
    let files = matches!(name, "github:issue" | "gitlab:issue");
    let milestone = name.ends_with(":milestone");
    // 重開、改標籤這些與里程碑的開關不帶內容：寫了也不會送
    let silent = ["reopen", ":milestone-close", "resolve", ":update-branch", ":auto-merge-off"];
    let edits = has(Need::Edit);
    let describes = edits && content.edit.as_ref().is_some_and(|one| one.describe);
    let silent = silent.iter().any(|one| name.ends_with(one)) || edits && !describes;
    // MR 與 issue 的都能指定是哪個 repo 的；沒寫就是資料夾的
    let elsewhere = has(Need::Target) && kind::names_repository(name);
    let merges = kind::merges(name);
    let method = content.way().filter(|_| merges);
    Content {
        target: keep(
            has(Need::Target)
                || has(Need::Tag)
                || has(Need::Quick)
                || has(Need::HowToOpen)
                || card_platform(name).is_some(),
            content.target,
        ),
        branch: keep(has(Need::Branch), content.branch),
        base: keep(opens, content.base),
        commit: keep(inline || has(Need::Commit) || has(Need::Branch) || has(Need::Tag), content.commit),
        project: keep(has(Need::Project), content.project),
        issue_type: keep(has(Need::IssueType), content.issue_type),
        status: keep(has(Need::Status), content.status),
        file: keep(inline, content.file),
        line: content.line.filter(|_| inline),
        draft: content.draft && (opens || name == "github:release"),
        squash: false,
        method,
        delete_branch: content.delete_branch.filter(|_| merges),
        title: content.title,
        body: keep(!silent, content.body),
        labels: if files { content.labels } else { Vec::new() },
        milestone: keep(files, content.milestone),
        due: keep(milestone, content.due),
        edit: content.edit.filter(|_| has(Need::Edit)),
        verdict: content.verdict.filter(|_| has(Need::Verdict)),
        comments: if has(Need::Verdict) { content.comments } else { Vec::new() },
        repository: keep(elsewhere, content.repository),
        comment: keep(has(Need::Comment) || has(Need::Thread), content.comment),
        before: keep(has(Need::Comment) || describes, content.before),
        quick: content.quick.filter(|_| has(Need::Quick)),
        images: content.images,
        multi: name == CHECKLIST || content.multi && is_question(name),
        recommend: content.recommend.filter(|_| is_question(name)),
        details: if is_question(name) { content.details } else { BTreeMap::new() },
        parts: if name == QUESTION || is_acceptance(name) { content.parts } else { Vec::new() },
        options: if is_question(name) { content.options } else { Vec::new() },
        links: if stays_here(name) { content.links } else { Vec::new() },
        run: content.run,
        run_name: content.run_name,
        run_timeout: content.run_timeout,
        tags: content.tags,
    }
}

/// GitLab 把一行開頭的 `/merge`、`/close` 當成命令執行：卡片寫的是留言，就只能是留言
fn commands(text: &str) -> Option<&str> {
    let mut code = false;
    text.lines().map(str::trim_end).find(|line| {
        code ^= line.trim_start().starts_with("```");
        let word = line.strip_prefix('/').and_then(|rest| rest.split(' ').next()).unwrap_or_default();
        !code && !word.is_empty() && word.chars().all(|one| one.is_ascii_lowercase() || one == '_')
    })
}

pub fn check_text(name: &str, content: &Content) -> Outcome {
    if content.title.lines().count() > 1 {
        return refused(tr("The title has to be a single line"));
    }
    let mut texts = content.comments.iter().map(|one| &one.body).chain([&content.body]);
    if name.starts_with("gitlab:")
        && let Some(line) = texts.clone().find_map(|text| commands(text))
    {
        return refused(trf!(
            "GitLab would run “{line}” as a command instead of showing it. Put something before the slash, or put the line in a code block.",
            line
        ));
    }
    if texts.any(|text| text.chars().count() > BODY_LIMIT) {
        return refused(trf!("The content is too long, at most {body_limit} characters", body_limit = BODY_LIMIT));
    }
    Ok(())
}

/// 提問的選項與卡片上的連結
fn check_choices(content: &mut Content) -> Outcome {
    for option in &mut content.options {
        *option = option.trim().to_owned();
        if option.lines().count() != 1 {
            return refused(tr("Each option has to be a single line of text (--option)"));
        }
    }
    let count = content.options.len();
    if count > OPTION_COUNT {
        return refused(trf!("At most {count} options", count = OPTION_COUNT));
    }
    if let Some(number) = content.recommend.iter().chain(content.details.keys()).find(|one| !(1..=count).contains(one))
    {
        return refused(trf!("There is no option {number}", number));
    }
    for link in &content.links {
        if !["https://", "http://"].iter().any(|scheme| link.url.starts_with(scheme)) {
            return refused(trf!("“{text}” is not a web address", text = link.url));
        }
    }
    Ok(())
}

/// 子項目、小題與檢查清單
fn check_parts(name: &str, content: &mut Content) -> Outcome {
    if name == CHECKLIST && content.options.is_empty() {
        return refused(tr("A checklist needs at least one item (--item)"));
    }
    if content.parts.len() > PART_COUNT {
        return refused(trf!("At most {count} parts on one card", count = PART_COUNT));
    }
    if !content.parts.is_empty() && !content.options.is_empty() {
        return refused(tr("Give each question its own options (--item 'question::first|second') instead of --option"));
    }
    for part in &mut content.parts {
        part.title = part.title.trim().to_owned();
        part.body = part.body.trim().to_owned();
        for option in &mut part.options {
            *option = option.trim().to_owned();
        }
        if iter::once(&part.title).chain(&part.options).any(|text| text.lines().count() != 1) {
            return refused(tr("Each part needs a title in a single line, and so does each of its options"));
        }
        if part.body.chars().count() > BODY_LIMIT || part.options.len() > OPTION_COUNT {
            return refused(trf!("Too long: {title}", title = part.title));
        }
        // 驗收的結果是固定的三種，提問的說明寫在卡片上
        if is_acceptance(name) { part.options.clear() } else { part.body.clear() }
    }
    Ok(())
}

fn check_label(label: &mut String) -> Outcome {
    *label = label.trim().to_owned();
    // `gh`、`glab` 用逗號分開標籤：帶逗號的會變成兩個
    if label.is_empty() || label.lines().count() != 1 || label.contains(',') {
        return refused(tr("A label is one line without commas (--label)"));
    }
    Ok(())
}

/// 開 issue 的標籤、里程碑與新里程碑的到期日
fn check_site(content: &mut Content) -> Outcome {
    for label in &mut content.labels {
        check_label(label)?;
    }
    content.milestone = content.milestone.trim().to_owned();
    if content.milestone.lines().count() > 1 {
        return refused(tr("The name of the milestone has to be a single line (--milestone)"));
    }
    content.due = content.due.trim().to_owned();
    if !content.due.is_empty() && (content.due.len() != 10 || content.due.parse::<Date>().is_err()) {
        return refused(tr("Write the due date as YYYY-MM-DD (--due)"));
    }
    Ok(())
}

/// 指令只有驗收能掛
fn check_run(name: &str, content: &mut Content) -> Outcome {
    content.run = content.run.trim().to_owned();
    content.run_name = content.run_name.trim().to_owned();
    let given = !content.run.is_empty() || !content.run_name.is_empty() || content.run_timeout.is_some();
    if !given {
        return Ok(());
    }
    if !is_acceptance(name) {
        return refused(tr("Only acceptance cards can have a command (--run)"));
    }
    if content.run.is_empty() {
        return refused(tr("There is nothing to run yet"));
    }
    if content.run_name.lines().count() > 1 || content.run_name.chars().count() > TAG_LENGTH {
        return refused(trf!(
            "The name of the button is one line of at most {count} characters (--run-name)",
            count = TAG_LENGTH
        ));
    }
    Ok(())
}

/// 去掉頭尾空白與重複的
fn check_tags(content: &mut Content) -> Outcome {
    let mut found: Vec<String> = Vec::new();
    for tag in &content.tags {
        let tag = tag.trim();
        if tag.is_empty() || tag.lines().count() > 1 || tag.chars().count() > TAG_LENGTH {
            return refused(trf!("A tag is one line of at most {count} characters (--tag)", count = TAG_LENGTH));
        }
        if !found.iter().any(|one| one == tag) {
            found.push(tag.to_owned());
        }
    }
    if found.len() > TAG_COUNT {
        return refused(trf!("At most {count} tags", count = TAG_COUNT));
    }
    content.tags = found;
    Ok(())
}

pub fn checked(directory: &Path, name: &str, mut content: Content) -> Outcome<Content> {
    let Some((service, wanted)) = kind::find(name) else {
        return refused(trf!("No category “{name}”; see all of them with `approval kinds`", name));
    };
    for text in [&mut content.title, &mut content.body, &mut content.target, &mut content.branch, &mut content.base] {
        *text = text.trim().to_owned();
    }
    for text in [&mut content.commit, &mut content.project, &mut content.issue_type, &mut content.status] {
        *text = text.trim().to_owned();
    }
    check_text(name, &content)?;
    check_run(name, &mut content)?;
    check_tags(&mut content)?;
    content.images = checked_images(name, &content.images)?;
    if matches!(service.id, "github" | "gitlab" | "git") && am_git::toplevel(directory).is_none() {
        return refused(trf!("{directory} is not in a git repo", directory = directory.display()));
    }
    let mut content = only_used(name, wanted, content);
    for need in wanted.needs {
        check_need(directory, name, *need, &mut content)?;
    }
    check_site(&mut content)?;
    if name.starts_with("gitlab:") && content.method == Some(MergeWay::Rebase) {
        return refused(tr(
            "GitLab decides between a merge commit and a rebase from the project settings; only squashing can be chosen",
        ));
    }
    if name == "github:auto-merge" && content.delete_branch == Some(true) {
        return refused(tr(
            "GitHub merges it later by itself, so only the settings of the repo decide whether the branch is deleted; leave out --delete-branch",
        ));
    }
    check_choices(&mut content)?;
    check_parts(name, &mut content)?;
    check_device_target(name, &content.target)?;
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
