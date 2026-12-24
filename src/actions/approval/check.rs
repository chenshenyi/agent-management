//! 提出一項之前的檢查：這個分類要的都有、用不到的不留，送出時才不會失敗或多送。

use std::fs::{self, File};
use std::io::Read as _;
use std::path::Path;

use am_device::{checked_app, checked_url};

use super::refused;
use crate::actions::worktree::device::card_platform;
use crate::model::approval::kind::{self, Kind, Need};
use crate::model::approval::{Content, Verdict};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_git::changes;

/// 一張卡片最多附幾張、每張多大
const IMAGE_COUNT: usize = 6;
const IMAGE_BYTES: u64 = 20 * 1024 * 1024;
/// GitHub 的上限是 65536 個字
const BODY_LIMIT: usize = 60_000;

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
        target: keep(has(Need::Target) || has(Need::Tag) || card_platform(name).is_some(), content.target),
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
        verdict: content.verdict.filter(|_| has(Need::Verdict)),
        comments: if has(Need::Verdict) { content.comments } else { Vec::new() },
        repository: keep(has(Need::Verdict), content.repository),
        images: content.images,
    }
}

pub fn check_text(content: &Content) -> Outcome {
    if content.title.lines().count() > 1 {
        return refused(tr("The title has to be a single line"));
    }
    let texts = content.comments.iter().map(|one| &one.body).chain([&content.body]);
    if texts.into_iter().any(|text| text.chars().count() > BODY_LIMIT) {
        return refused(trf!("The content is too long, at most {body_limit} characters", body_limit = BODY_LIMIT));
    }
    Ok(())
}

/// 附圖只給 iOS、Android 的驗收卡片：別的分類會送出去，卡片上看到的就要是送出的。回傳絕對路徑
fn checked_images(name: &str, files: &[String]) -> Outcome<Vec<String>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    if card_platform(name).is_none() {
        return refused(tr("Only acceptance:ios and acceptance:android can have images (--attach)"));
    }
    if files.len() > IMAGE_COUNT {
        return refused(trf!("At most {count} images", count = IMAGE_COUNT));
    }
    files
        .iter()
        .map(|file| {
            let full = fs::canonicalize(file)
                .map_err(|error| Problem::io(tr("open the attachment"), Path::new(file), &error))?;
            let size = fs::metadata(&full).map_err(|error| Problem::io(tr("read"), &full, &error))?.len();
            let mut start = [0; 8];
            let read = File::open(&full).and_then(|mut opened| opened.read(&mut start));
            let count = read.map_err(|error| Problem::io(tr("read"), &full, &error))?;
            if size > IMAGE_BYTES || image_extension(start.get(..count).unwrap_or_default()).is_none() {
                return refused(trf!("Not a PNG or JPEG image of at most 20 MB: {file}", file));
            }
            Ok(full.to_string_lossy().into_owned())
        })
        .collect()
}

/// 照開頭的位元組認圖片
pub fn image_extension(start: &[u8]) -> Option<&'static str> {
    if start.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if start.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else {
        None
    }
}

/// 裝置驗收卡片的 `--target`：要開的網址，或要啟動的 App 代號
fn check_device_target(name: &str, target: &str) -> Outcome {
    if card_platform(name).is_none() || target.is_empty() {
        return Ok(());
    }
    let found = if target.contains(':') { checked_url(target) } else { checked_app(target) };
    found.map(drop).map_err(Problem::Refused)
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
    check_text(&content)?;
    content.images = checked_images(name, &content.images)?;
    if matches!(service.id, "github" | "gitlab" | "git") && am_git::toplevel(directory).is_none() {
        return refused(trf!("{directory} is not in a git repo", directory = directory.display()));
    }
    let mut content = only_used(name, wanted, content);
    for need in wanted.needs {
        check_need(directory, name, *need, &mut content)?;
    }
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
