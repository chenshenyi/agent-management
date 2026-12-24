//! 正在 review 的 MR，存在 `reviews.json`（XDG state）：抓下來的是哪一版、別人的留言、哪些檔案看過了。
//! 自己寫的意見在 `comments.json`。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use am_core::file;
use am_core::problem::Outcome;
use am_forge::MrState;
use am_forge::board::feedback::Comment;
pub use am_plugin::Version;

/// 檔案格式版本（docs/formats.md）
const VERSION: u32 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    pub url: String,
    pub title: String,
    pub author: String,
    pub state: MrState,
    /// MR 的分支與要合併進的分支
    pub branch: String,
    pub base: String,
    /// 使用者自己開的
    pub mine: bool,
    /// 抓下來的是哪一版：MR 分支的 commit、從哪裡分出來、兩者之間的改動合成的 commit
    pub head: String,
    pub start: String,
    pub commit: String,
    /// 網站上還沒解決的留言
    pub comments: Vec<Comment>,
    /// 看過的檔案 → 看的時候內容的代號；內容變了就不算看過
    pub viewed: BTreeMap<String, String>,
    /// 在哪些 checkout（根目錄）打開著
    pub folders: BTreeSet<PathBuf>,
    /// 什麼時候抓的（Unix 秒）
    pub fetched: i64,
}

impl Request {
    pub fn version(&self, key: &str) -> Version {
        Version {
            request: key.to_owned(),
            head: self.head.clone(),
            start: self.start.clone(),
            commit: self.commit.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Reviews {
    pub version: u32,
    /// `github.com/owner/repo#7` → 那個 MR
    pub requests: BTreeMap<String, Request>,
}

impl Reviews {
    /// 在 `top` 打開著的
    pub fn opened(self, top: &Path) -> Vec<(String, Request)> {
        self.requests.into_iter().filter(|(_, one)| one.folders.contains(top)).collect()
    }
}

#[derive(Debug, Clone)]
pub struct ReviewFile {
    path: PathBuf,
    lock: PathBuf,
}

impl ReviewFile {
    pub const fn new(path: PathBuf, lock: PathBuf) -> Self {
        Self { path, lock }
    }

    pub fn load(&self) -> Outcome<Reviews> {
        file::load(&self.path)
    }

    pub fn update(&self, change: impl FnOnce(&mut Reviews) -> Outcome) -> Outcome {
        file::update(&self.path, &self.lock, |all: &mut Reviews| {
            all.version = VERSION;
            change(all)
        })
    }
}
