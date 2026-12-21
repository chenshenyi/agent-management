//! GitHub 上分支對應的 pull request（MR）：用使用者已經登入的 `gh` 唯讀查詢。
//! 沒裝 `gh`、沒登入、沒有 GitHub remote、連不上都當作沒有，不報錯。

pub mod cards;

use std::io::Read as _;
use std::path::Path;
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use am_core::paths;

/// 查一次最多等多久
const TIMEOUT: Duration = Duration::from_secs(15);
const STEP: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MrState {
    Open,
    Draft,
    Merged,
    Closed,
}

impl MrState {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Open => "開啟",
            Self::Draft => "草稿",
            Self::Merged => "已合併",
            Self::Closed => "已關閉",
        }
    }

    /// `--json` 裡的名稱
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Draft => "draft",
            Self::Merged => "merged",
            Self::Closed => "closed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRequest {
    pub number: u64,
    pub state: MrState,
    pub url: String,
}

/// 解析 `gh pr list --json number,state,isDraft,url` 的輸出，取第一筆
pub fn parse(json: &str) -> Option<MergeRequest> {
    let listed: Value = serde_json::from_str(json).ok()?;
    let first = listed.as_array()?.first()?;
    let draft = first.get("isDraft").and_then(Value::as_bool).unwrap_or(false);
    let state = match first.get("state")?.as_str()? {
        "OPEN" if draft => MrState::Draft,
        "OPEN" => MrState::Open,
        "MERGED" => MrState::Merged,
        _ => MrState::Closed,
    };
    Some(MergeRequest {
        number: first.get("number")?.as_u64()?,
        state,
        url: first.get("url").and_then(Value::as_str).unwrap_or_default().to_owned(),
    })
}

/// `directory`（repo 或 worktree）裡 `branch` 最近的一個 pull request
#[must_use]
pub fn lookup(directory: &Path, branch: &str) -> Option<MergeRequest> {
    if branch.is_empty() {
        return None;
    }
    let mut child = paths::command("gh")
        .args(["pr", "list", "--head", branch, "--state", "all", "--limit", "1", "--json", "number,state,isDraft,url"])
        .current_dir(directory)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait().ok()? {
            Some(status) => break status,
            None if started.elapsed() >= TIMEOUT => {
                drop(child.kill());
                drop(child.wait());
                return None;
            }
            None => thread::sleep(STEP),
        }
    };
    let mut output = String::new();
    child.stdout.take()?.read_to_string(&mut output).ok()?;
    if status.success() { parse(&output) } else { None }
}

#[cfg(test)]
mod tests {
    use super::{MrState, parse};

    #[test]
    fn reads_the_first_pull_request() {
        let draft = r#"[{"number":7,"state":"OPEN","isDraft":true,"url":"https://github.com/o/r/pull/7"}]"#;
        let found = parse(draft).unwrap();
        assert_eq!((found.number, found.state), (7, MrState::Draft));
        for (state, expected) in [("OPEN", MrState::Open), ("MERGED", MrState::Merged), ("CLOSED", MrState::Closed)] {
            let json = format!(r#"[{{"number":1,"state":"{state}","isDraft":false,"url":""}}]"#);
            assert_eq!(parse(&json).unwrap().state, expected, "{state}");
        }
        assert_eq!(parse("[]"), None);
        assert_eq!(parse("not json"), None);
    }
}
