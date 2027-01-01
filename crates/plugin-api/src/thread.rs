//! MR 上的一串留言：內建的分頁交給主程式，在中間欄打開。

use serde::{Deserialize, Serialize};

/// 留言裡的一則，照網站上的原文
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    /// 改它的時候用的代號（`am_forge::pull::notes`）
    pub id: String,
    pub author: String,
    pub body: String,
    /// 使用者自己寫的，可以改
    pub mine: bool,
    /// 什麼時候寫的（RFC 3339）；沒問到是空的
    pub at: String,
}

/// 一串還沒解決的留言，或 review、MR 下面的一則留言
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Comment {
    pub url: String,
    pub author: String,
    /// 留在哪個檔案；不是留在程式碼上的是空的
    pub path: String,
    pub line: Option<u64>,
    /// 留在被刪掉的行，行號是改之前的
    pub removed: bool,
    /// 整串的內容，回覆接在後面
    pub body: String,
    /// 整串的每一則
    pub notes: Vec<Note>,
}

impl Comment {
    /// `src/a.rs:12`；不是留在程式碼上的是空的
    #[must_use]
    pub fn place(&self) -> String {
        self.line.map_or_else(|| self.path.clone(), |line| format!("{}:{line}", self.path))
    }
}

/// 哪個 MR 上的哪一串
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Thread {
    /// `github.com/owner/repo#7`
    pub request: String,
    pub comment: Comment,
}
