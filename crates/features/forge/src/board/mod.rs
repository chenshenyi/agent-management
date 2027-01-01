//! 一個 repo 的 MR 總覽：目前分支的 MR（檢查、review、會關掉的 issue）與開啟中的 MR。
//! 視窗的 MR 分頁與命令列 `mr board`、`github board`、`gitlab board` 共用。

pub mod feedback;
pub(crate) mod github;
pub(crate) mod gitlab;
pub mod pending;
pub mod search;

use std::path::Path;

use am_git::remote;
use serde::Serialize;
use serde_json::Value;

use crate::{Forge, MrState};
use am_core::locale::tr;
use am_core::trf;
use feedback::{Check, Comment};
use pending::Reason;

/// 開啟中的 MR 最多看幾個，最近有動靜的在前
pub const REQUESTS: usize = 100;
/// 最近合併的最多列幾個
pub const MERGED: usize = 10;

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
    /// 為什麼要處理它；不必處理的是空的
    pub reasons: Vec<Reason>,
    /// 網站上那一則未讀通知（GitLab 是待辦）的代號，標成已讀用
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<String>,
    /// 誰開的：`note` 有時寫的是別的（草稿）。開啟中的與找出來的才有
    #[serde(skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// 最近一次有動靜（RFC 3339）；只有找出來的（[`search`]）才有
    #[serde(skip_serializing_if = "String::is_empty")]
    pub updated: String,
}

impl Entry {
    /// 標上 MR 的狀態
    fn marked(self, state: MrState) -> Self {
        Self { note: state.label().to_owned(), tone: state.tone(), ..self }
    }

    /// 開啟中清單的一列：一般的寫作者，草稿等寫狀態
    fn listed(self, state: MrState, author: String) -> Self {
        let shown = match state {
            MrState::Open if author.is_empty() => Self { tone: "", ..self.marked(state) },
            MrState::Open => Self { note: author.clone(), ..self },
            MrState::Draft | MrState::Merged | MrState::Closed => self.marked(state),
        };
        Self { author, ..shown }
    }

    /// 照狀態找出來的一列：狀態已經知道，都寫作者；草稿混在開啟中的裡面，還是要看得出來
    fn found(self, state: MrState, author: String) -> Self {
        let shown = if state == MrState::Draft { self.marked(state) } else { Self { note: author.clone(), ..self } };
        Self { author, ..shown }
    }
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
    /// 還沒合併也沒關閉
    pub open: bool,
    /// 要合併進哪個分支
    pub base: String,
    pub facts: Vec<Fact>,
    /// 合併出來的 commit；還沒合併是空的
    pub merged: String,
    /// 網站上這個 MR 的最後一個 commit
    pub head: String,
    /// 合併後會關掉的 issue
    pub closes: Vec<Entry>,
    /// 失敗的檢查
    pub failed: Vec<Check>,
    /// 還沒處理的留言
    pub comments: Vec<Comment>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Board {
    pub branch: String,
    pub current: Option<Current>,
    /// 要處理的 MR：有未讀的、等人 review 的、自己的要修改的。急的在前；已經關閉但還有未讀的也在這裡
    pub pending: Vec<Entry>,
    /// 開啟中的 MR，也包含上面那些
    pub requests: Vec<Entry>,
    /// 最近合併進目前分支的 MR；`note` 是合併出來的 commit
    pub merged: Vec<Entry>,
    /// 有一部分查不到的原因（例如讀不到通知）
    pub problems: Vec<String>,
}

fn fact(text: impl Into<String>, tone: &'static str) -> Fact {
    Fact { text: text.into(), tone }
}

pub(crate) fn text(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// 已經合併的 MR 那一項狀況：合併到哪、是哪個 commit
fn landed(base: &str, commit: &str) -> Fact {
    let short: String = commit.chars().take(7).collect();
    fact(trf!("Merged into {base} as {commit}", base, commit = short), "mr-merged")
}

impl Board {
    /// 開啟中、不必處理的 MR
    pub fn rest(&self) -> impl Iterator<Item = &Entry> {
        self.requests.iter().filter(|one| one.reasons.is_empty())
    }
}

/// 這個 repo 的 remote 要在 `forge` 那一家
pub(crate) fn served(directory: &Path, forge: Forge) -> Result<(), String> {
    let address = remote::web_url(directory).ok().flatten().ok_or_else(|| tr("This folder has no known git remote"))?;
    if forge.serves(Some(&address)) {
        return Ok(());
    }
    Err(trf!("This repo is not on {name} ({address})", name = forge.name(), address))
}

/// 查不到時提醒要先裝好工具並登入
pub(crate) fn signed_in(problem: &str, forge: Forge) -> String {
    trf!("{problem}\n{tool} has to be installed and signed in.", problem, tool = forge.tool())
}

/// 向 `forge` 查 `directory` 這個 repo；`branch` 空的就不查目前分支
///
/// # Errors
///
/// repo 不在那一家、`gh`／`glab` 沒安裝、沒登入、沒有 remote 或連不上。
pub fn fetch(directory: &Path, branch: &str, forge: Forge) -> Result<Board, String> {
    served(directory, forge)?;
    let found = match forge {
        Forge::GitHub => github::fetch(directory, branch),
        Forge::GitLab => gitlab::fetch(directory, branch),
    };
    found.map_err(|problem| signed_in(&problem, forge))
}
