//! 分支對應的 MR：GitHub 的 pull request 用使用者已經登入的 `gh`、GitLab 的 merge request 用 `glab`，唯讀查詢。
//! 沒裝、沒登入、沒有對應的 remote、連不上都當作沒有，不報錯。

pub mod cards;
mod gitlab;

use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use am_core::paths;
use am_git::remote;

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

/// MR 在哪一種代管服務上
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forge {
    GitHub,
    GitLab,
}

impl MergeRequest {
    /// 照各家的寫法：GitHub `#12`、GitLab `!12`
    #[must_use]
    pub fn reference(&self) -> String {
        let sigil = match self.forge {
            Forge::GitHub => '#',
            Forge::GitLab => '!',
        };
        format!("{sigil}{}", self.number)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRequest {
    pub forge: Forge,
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
        forge: Forge::GitHub,
        number: first.get("number")?.as_u64()?,
        state,
        url: first.get("url").and_then(Value::as_str).unwrap_or_default().to_owned(),
    })
}

/// 照 remote 的網頁位址決定問誰；主機名稱看不出來（自架）或沒有 remote 就兩個都試
fn candidates(remote: Option<&str>) -> &'static [Forge] {
    let host = remote.and_then(|url| url.split('/').nth(2)).unwrap_or_default();
    if host.contains("github") {
        &[Forge::GitHub]
    } else if host.contains("gitlab") {
        &[Forge::GitLab]
    } else {
        &[Forge::GitHub, Forge::GitLab]
    }
}

fn github(directory: &Path, branch: &str) -> Command {
    let mut command = paths::command("gh");
    command
        .args(["pr", "list", "--head", branch, "--state", "all", "--limit", "1", "--json", "number,state,isDraft,url"])
        .current_dir(directory)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1");
    command
}

/// 跑一次查詢，最多等 [`TIMEOUT`]；失敗是 `None`
fn output(mut command: Command) -> Option<String> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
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
    let mut found = String::new();
    child.stdout.take()?.read_to_string(&mut found).ok()?;
    status.success().then_some(found)
}

/// `directory`（repo 或 worktree）裡 `branch` 最近的一個 MR
#[must_use]
pub fn lookup(directory: &Path, branch: &str) -> Option<MergeRequest> {
    if branch.is_empty() {
        return None;
    }
    let address = remote::web_url(directory).ok().flatten();
    candidates(address.as_deref()).iter().find_map(|forge| match forge {
        Forge::GitHub => parse(&output(github(directory, branch))?),
        Forge::GitLab => gitlab::parse(&output(gitlab::command(directory, branch))?),
    })
}

#[cfg(test)]
mod tests {
    use super::{Forge, MrState, candidates, parse};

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

    #[test]
    fn the_remote_host_picks_the_tool() {
        assert_eq!(candidates(Some("https://github.com/o/r")), [Forge::GitHub]);
        assert_eq!(candidates(Some("https://gitlab.example.com/g/s/r")), [Forge::GitLab]);
        // 路徑裡的字不算
        assert_eq!(candidates(Some("https://code.example.com/gitlab/r")), [Forge::GitHub, Forge::GitLab]);
        assert_eq!(candidates(None), [Forge::GitHub, Forge::GitLab]);
    }
}
