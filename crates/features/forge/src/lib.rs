//! 分支對應的 MR：GitHub 的 pull request 用使用者已經登入的 `gh`、GitLab 的 merge request 用 `glab`，唯讀查詢。
//! 沒裝、沒登入、沒有對應的 remote、連不上都當作沒有，不報錯。

pub mod board;
pub mod cards;
mod gitlab;

use std::io::Read;
use std::mem;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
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

/// 要問哪幾家（使用者可以各自停用）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hosts {
    pub github: bool,
    pub gitlab: bool,
}

impl Hosts {
    pub const ALL: Self = Self { github: true, gitlab: true };

    const fn has(self, forge: Forge) -> bool {
        match forge {
            Forge::GitHub => self.github,
            Forge::GitLab => self.gitlab,
        }
    }
}

/// 視窗開著時會變的 [`Hosts`]：設定一改，查詢的一方下一次就照新的
#[derive(Debug, Clone)]
pub struct SharedHosts(Arc<Mutex<Hosts>>);

impl Default for SharedHosts {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Hosts::ALL)))
    }
}

impl SharedHosts {
    #[must_use]
    pub fn get(&self) -> Hosts {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 回傳有沒有變
    pub fn set(&self, hosts: Hosts) -> bool {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        mem::replace(&mut *held, hosts) != hosts
    }
}

impl Forge {
    const fn name(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
        }
    }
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

/// 在 `directory` 裡跑、不會停下來問話的 `gh`
fn gh(directory: &Path) -> Command {
    let mut command = paths::command("gh");
    command.current_dir(directory).env("GH_PROMPT_DISABLED", "1").env("GH_NO_UPDATE_NOTIFIER", "1");
    command
}

fn github(directory: &Path, branch: &str) -> Command {
    let mut command = gh(directory);
    command.args(["pr", "list", "--head", branch, "--state", "all", "--limit", "1"]);
    command.args(["--json", "number,state,isDraft,url"]);
    command
}

/// 在另一個執行緒讀完：輸出超過管線緩衝區時，不邊讀的話子行程會卡住
fn drain(pipe: Option<impl Read + Send + 'static>) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut found = String::new();
        if let Some(mut pipe) = pipe {
            drop(pipe.read_to_string(&mut found));
        }
        found
    })
}

/// 跑一次查詢，最多等 [`TIMEOUT`]；失敗回傳原因（錯誤輸出的第一行）
fn run(mut command: Command) -> Result<String, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("執行不了（沒安裝？）：{error}"))?;
    let output = drain(child.stdout.take());
    let errors = drain(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => break status,
            None if started.elapsed() >= TIMEOUT => {
                drop(child.kill());
                drop(child.wait());
                return Err("太久沒有回應".to_owned());
            }
            None => thread::sleep(STEP),
        }
    };
    if status.success() {
        return output.join().map_err(|_panic| "讀不到輸出".to_owned());
    }
    let errors = errors.join().unwrap_or_default();
    Err(errors.lines().find(|line| !line.trim().is_empty()).unwrap_or("查詢失敗").trim().to_owned())
}

/// `directory`（repo 或 worktree）裡 `branch` 最近的一個 MR；只問 `hosts` 裡在用的
#[must_use]
pub fn lookup(directory: &Path, branch: &str, hosts: Hosts) -> Option<MergeRequest> {
    if branch.is_empty() {
        return None;
    }
    let address = remote::web_url(directory).ok().flatten();
    candidates(address.as_deref()).iter().filter(|forge| hosts.has(**forge)).find_map(|forge| match forge {
        Forge::GitHub => parse(&run(github(directory, branch)).ok()?),
        Forge::GitLab => gitlab::parse(&run(gitlab::command(directory, branch)).ok()?),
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
