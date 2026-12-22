//! 一個 repo 的 MR 與 issue 總覽：目前分支的 MR（檢查、review、會關掉的 issue）、開啟中的 MR 與 issue。
//! 視窗的「MR」分頁與命令列 `forge` 共用。

mod github;
mod gitlab;

use std::path::Path;

use am_git::remote;
use serde::Serialize;
use serde_json::Value;

use crate::{Forge, Hosts, candidates};

/// 清單最多列幾筆
pub const LIMIT: usize = 30;

/// 一個 MR 或 issue
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// `#12`、`!12`
    pub reference: String,
    pub title: String,
    pub url: String,
    /// 右邊的小字：狀態、作者或指派給誰
    pub note: String,
    /// 語意色：`success`、`accent`、`danger`、`warning`、`muted`；空的是一般
    pub tone: &'static str,
}

/// 目前分支那個 MR 的一項狀況（檢查、review…）
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fact {
    pub text: String,
    pub tone: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Current {
    pub request: Entry,
    pub facts: Vec<Fact>,
    /// 合併後會關掉的 issue
    pub closes: Vec<Entry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Board {
    pub branch: String,
    pub current: Option<Current>,
    pub requests: Vec<Entry>,
    pub issues: Vec<Entry>,
    /// 有一部分查不到的原因（例如 repo 關掉了 issue）
    pub problems: Vec<String>,
}

fn fact(text: impl Into<String>, tone: &'static str) -> Fact {
    Fact { text: text.into(), tone }
}

fn text(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn array(json: &str) -> Result<Vec<Value>, String> {
    serde_json::from_str(json).map_err(|error| format!("看不懂回傳的內容：{error}"))
}

/// 查 `directory` 這個 repo，只問 `hosts` 裡在用的；`branch` 空的就不查目前分支
///
/// # Errors
///
/// 對應的那一家停用了、`gh`／`glab` 沒安裝、沒登入、沒有對應的 remote 或連不上。
pub fn fetch(directory: &Path, branch: &str, hosts: Hosts) -> Result<Board, String> {
    let address = remote::web_url(directory).ok().flatten().ok_or("這個資料夾沒有認得的 git remote")?;
    let possible = candidates(Some(&address));
    if !possible.iter().any(|forge| hosts.has(*forge)) {
        let names: Vec<&str> = possible.iter().map(|forge| forge.name()).collect();
        return Err(format!("{} 已移除；到設定的「Git 倉庫」加回來", names.join("、")));
    }
    let mut failures = Vec::new();
    for forge in possible.iter().filter(|forge| hosts.has(**forge)) {
        let found = match forge {
            Forge::GitHub => github::fetch(directory, branch),
            Forge::GitLab => gitlab::fetch(directory, branch),
        };
        match found {
            Ok(board) => return Ok(board),
            Err(problem) => failures.push(problem),
        }
    }
    failures.push("需要安裝並登入 gh（GitHub）或 glab（GitLab）。".to_owned());
    Err(failures.join("\n"))
}
