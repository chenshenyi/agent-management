//! 書籤，存在 `bookmarks.json`（XDG data）。每個書籤屬於一個資料夾，裡面的資料夾都看得到。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use am_core::file;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 檔案格式版本（docs/formats.md）
const VERSION: u32 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bookmark {
    /// 短代號，命令列用它指定
    pub id: String,
    pub title: String,
    /// 完整的網址
    pub address: String,
    /// 屬於哪個資料夾（正規化過）
    pub directory: PathBuf,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Bookmarks {
    pub version: u32,
    /// 舊的在前
    pub bookmarks: Vec<Bookmark>,
}

impl Bookmarks {
    /// 用代號（或它的開頭）找第幾個；不唯一或找不到都是錯誤
    pub fn position(&self, prefix: &str) -> Outcome<usize> {
        let all = self.bookmarks.iter().enumerate();
        let mut matching = all.filter(|(_, one)| !prefix.is_empty() && one.id.starts_with(prefix));
        match (matching.next(), matching.next()) {
            (Some((at, _)), None) => Ok(at),
            (None, _) => Err(Problem::Refused(trf!("No bookmark {prefix}", prefix))),
            (Some(_), Some(_)) => {
                Err(Problem::Refused(trf!("{prefix} matches more than one; give more of it", prefix)))
            }
        }
    }

    pub fn find(&mut self, prefix: &str) -> Outcome<&mut Bookmark> {
        let at = self.position(prefix)?;
        self.bookmarks.get_mut(at).ok_or_else(|| Problem::Refused(tr("This bookmark is gone").to_owned()))
    }
}

#[derive(Debug, Clone)]
pub struct BookmarkFile {
    path: PathBuf,
    lock: PathBuf,
}

impl BookmarkFile {
    pub const fn new(path: PathBuf, lock: PathBuf) -> Self {
        Self { path, lock }
    }

    pub fn load(&self) -> Outcome<Bookmarks> {
        file::load(&self.path)
    }

    pub fn update(&self, change: impl FnOnce(&mut Bookmarks) -> Outcome) -> Outcome {
        file::update(&self.path, &self.lock, |all: &mut Bookmarks| {
            all.version = VERSION;
            change(all)
        })
    }
}
