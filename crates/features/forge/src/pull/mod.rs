//! 單獨看一個 MR 要知道的：它是哪一個、從哪裡合併到哪裡、上面的留言、誰核准了。唯讀查詢；`notes` 是改一則自己的留言。

pub mod auto;
pub mod detail;
pub(crate) mod github;
pub(crate) mod gitlab;
mod issue;
pub mod merge;
pub mod notes;
pub mod talk;

pub use gitlab::reviewers;
pub use issue::{Issue, issue};

use std::path::Path;

use crate::address::Address;
use crate::board::feedback::Comment;
use crate::{Forge, MrState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pull {
    pub address: Address,
    pub url: String,
    pub title: String,
    pub body: String,
    pub author: String,
    pub state: MrState,
    /// MR 的分支；從 fork 開的可能跟本機的分支同名
    pub branch: String,
    pub fork: bool,
    /// 要合併進的分支，與查的時候它的 commit（已經合併的是合併當時的）
    pub base: String,
    pub base_commit: String,
}

/// 等著使用者 review 的一個 MR
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requested {
    pub address: Address,
    pub url: String,
    pub title: String,
    /// 最後一次有動靜的時間，照網站的寫法（RFC 3339）
    pub updated: String,
}

/// 檢查跑得怎麼樣
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checks {
    Passed,
    Running,
    Failed,
}

/// 一個 MR 現在離合併有多遠
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub state: MrState,
    /// 分支最新的 commit
    pub head: String,
    /// 請了誰 review，或誰 review 過
    pub reviewers: Vec<String>,
    pub approved: Vec<String>,
    /// 誰要求修改
    pub blocked: Vec<String>,
    /// 沒有檢查是 `None`
    pub checks: Option<Checks>,
}

/// 查一個 MR；`which` 是號碼、網址或分支名稱
///
/// # Errors
///
/// 沒有這個 MR、工具沒安裝、沒登入或連不上。
pub fn view(directory: &Path, forge: Forge, which: &str) -> Result<Pull, String> {
    match forge {
        Forge::GitHub => github::view(directory, which),
        Forge::GitLab => gitlab::view(directory, which),
    }
}

/// 還沒解決的留言，與這個 MR 是不是使用者自己開的
///
/// # Errors
///
/// 工具失敗或連不上。
pub fn talk(directory: &Path, pull: &Pull) -> Result<(Vec<Comment>, bool), String> {
    match pull.address.forge {
        Forge::GitHub => github::talk(directory, &pull.address),
        Forge::GitLab => gitlab::talk(directory, pull),
    }
}

/// 網站上請使用者 review、還開著的全部 MR；一台主機一次查完，不分 repo。`directory` 只是在哪裡執行；
/// GitHub 不看 `host`，`gh` 自己知道
///
/// # Errors
///
/// 工具沒安裝、沒登入或連不上：不知道有沒有，不是沒有。
pub fn requested(directory: &Path, forge: Forge, host: &str) -> Result<Vec<Requested>, String> {
    match forge {
        Forge::GitHub => github::requested(directory),
        Forge::GitLab => gitlab::requested(directory, host),
    }
}

/// 第 `number` 個 MR 的狀況；`repository` 是 `github.com/owner/repo`，空的是 `directory` 這個 repo
///
/// # Errors
///
/// 工具沒安裝、沒登入、沒有這個 MR 或連不上。
pub fn standing(directory: &Path, forge: Forge, repository: &str, number: &str) -> Result<Standing, String> {
    match forge {
        Forge::GitHub => github::standing(directory, repository, number),
        Forge::GitLab => gitlab::standing(directory, repository, number),
    }
}
