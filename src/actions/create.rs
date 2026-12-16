//! 開新 session：建立分支與 worktree，然後在背景無頭執行。

use std::path::Path;

use jiff::Timestamp;
use uuid::Uuid;

use super::{Context, run};
use crate::session::{FORMAT_VERSION, Session};
use crate::system::git;
use crate::system::problem::{Outcome, Problem};

const BRANCH_PREFIX: &str = "agent/";
const SLUG_LIMIT: usize = 32;

/// 標題轉成可以當分支與資料夾名稱的字串
fn slug(title: &str) -> String {
    let words: Vec<String> = title
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    let joined: String = words.join("-").chars().take(SLUG_LIMIT).collect();
    let trimmed = joined.trim_end_matches('-');
    if trimmed.is_empty() { "session".to_owned() } else { trimmed.to_owned() }
}

/// `title` 空白時取提示詞的第一行
pub fn create(context: &Context, directory: &Path, title: &str, prompt: &str) -> Outcome<Session> {
    if prompt.trim().is_empty() {
        return Err(Problem::Refused("任務內容不可以是空的".to_owned()));
    }
    let repository = git::root(directory)?;
    let title = match title.trim() {
        "" => prompt.trim().lines().next().unwrap_or_default().chars().take(SLUG_LIMIT).collect(),
        given => given.to_owned(),
    };
    let id = Uuid::new_v4().to_string();
    let name = format!("{}-{}", slug(&title), id.chars().take(8).collect::<String>());
    let parent = &context.config.worktree.directory;
    let session = Session {
        version: FORMAT_VERSION,
        worktree: repository.join(parent).join(&name),
        branch: format!("{BRANCH_PREFIX}{name}"),
        created_at: Timestamp::now().to_string(),
        id,
        title,
        repository,
    };
    if parent.is_relative() {
        git::exclude(&session.repository, parent)?;
    }
    git::add_worktree(&session.repository, &session.worktree, &session.branch)?;
    context.store.save(&session)?;
    run::start(context, &session, prompt)?;
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn slug_is_safe_for_branch_names() {
        let cases = [
            ("Fix the bug!", "fix-the-bug"),
            ("修正 登入..流程", "修正-登入-流程"),
            ("///", "session"),
            ("", "session"),
        ];
        for (title, expected) in cases {
            assert_eq!(slug(title), expected, "{title:?}");
        }
    }
}
