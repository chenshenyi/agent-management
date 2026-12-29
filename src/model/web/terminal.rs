//! 側欄上開著的終端機，存在 `terminals.json`（XDG data）。只記有哪些；shell 活在開著的視窗裡，重開 App 後點到才開新的。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use am_core::file;
use am_core::id::unique;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 檔案格式版本（docs/formats.md）
const VERSION: u32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Terminal {
    /// 短代號，命令列用它指定
    pub id: String,
    /// 這個資料夾的第幾個，從 1 起
    pub number: u32,
    /// 裡面的程式設的標題；沒設過是空的
    pub title: String,
    /// 開在哪個資料夾；shell 裡面 `cd` 走了也不變
    pub directory: PathBuf,
    /// 在裡面接手的 session
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

impl Terminal {
    /// 側欄上的名稱
    pub fn label(&self) -> String {
        if self.title.is_empty() { trf!("Terminal {number}", number = self.number) } else { self.title.clone() }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Terminals {
    pub version: u32,
    /// 先開的在前
    pub terminals: Vec<Terminal>,
}

impl Terminals {
    /// 用代號（或它的開頭）找第幾個；不唯一或找不到都是錯誤
    pub fn position(&self, prefix: &str) -> Outcome<usize> {
        let missing = || trf!("No terminal {prefix}", prefix);
        let found = unique(self.terminals.iter().enumerate(), prefix, |(_, one)| &one.id, missing);
        found.map(|(at, _)| at).map_err(Problem::Refused)
    }
}

impl file::Content for Terminals {
    fn settle(&mut self) {
        self.version = VERSION;
    }
}

pub type TerminalFile = file::Stored<Terminals>;
