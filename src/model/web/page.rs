//! 側欄上開著的網頁，存在 `pages.json`（XDG data）：重開 App 之後還在，點到才載入。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use am_core::file;
use am_core::id::unique;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 檔案格式版本（docs/formats.md）
const VERSION: u32 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Page {
    /// 短代號，命令列用它指定
    pub id: String,
    /// 網頁自己的標題；還沒載入過是空的
    pub title: String,
    /// 完整的網址；剛開、還沒輸入網址的是空的
    pub address: String,
    /// 列在哪個資料夾的卡片裡
    pub directory: PathBuf,
}

impl Page {
    /// 側欄上的名稱
    pub fn label(&self) -> String {
        let shown = if self.title.is_empty() { &self.address } else { &self.title };
        if shown.is_empty() { tr("New page").to_owned() } else { shown.clone() }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Pages {
    pub version: u32,
    /// 先開的在前
    pub pages: Vec<Page>,
}

impl Pages {
    /// 用代號（或它的開頭）找第幾個；不唯一或找不到都是錯誤
    pub fn position(&self, prefix: &str) -> Outcome<usize> {
        let missing = || trf!("No web page {prefix}", prefix);
        let found = unique(self.pages.iter().enumerate(), prefix, |(_, one)| &one.id, missing);
        found.map(|(at, _)| at).map_err(Problem::Refused)
    }
}

impl file::Content for Pages {
    fn settle(&mut self) {
        self.version = VERSION;
    }
}

pub type PageFile = file::Stored<Pages>;
