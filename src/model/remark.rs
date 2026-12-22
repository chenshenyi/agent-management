//! 使用者看改動時在某幾行寫下的意見，存在 `comments.json`（XDG data）。
//! 除了行號也記著那幾行的內容：agent 改過之後行號會變，靠內容找回原來的地方。

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use am_core::file;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 檔案格式版本（docs/formats.md）
const VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// 還沒送出去
    #[default]
    Open,
    Sent,
    Resolved,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => tr("Not sent yet"),
            Self::Sent => tr("Sent"),
            Self::Resolved => tr("Resolved"),
        }
    }
}

/// 哪一段程式碼
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    /// 相對 repo 根目錄（不在 repo 裡就是資料夾）
    pub path: String,
    /// 被刪掉的行，行號是改之前的
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// 第一行的行號（從 1 起）
    pub line: usize,
    /// 那幾行的內容，不含換行
    pub code: Vec<String>,
}

impl Place {
    pub const fn last(&self) -> usize {
        self.line.saturating_add(self.code.len().saturating_sub(1))
    }

    /// `src/a.rs:12` 或 `src/a.rs:12-14`
    pub fn label(&self) -> String {
        if self.code.len() > 1 {
            format!("{}:{}-{}", self.path, self.line, self.last())
        } else {
            format!("{}:{}", self.path, self.line)
        }
    }

    /// 現在在 `lines`（行號、內容）的哪裡：內容一樣的裡面離原本行號最近的，回傳第一行的行號
    pub fn find(&self, lines: &[(usize, &str)]) -> Option<usize> {
        if self.code.is_empty() {
            return None;
        }
        let same = |window: &&[(usize, &str)]| window.iter().zip(&self.code).all(|((_, text), code)| text == code);
        let found = lines.windows(self.code.len()).filter(same).filter_map(|window| window.first());
        found.map(|(number, _)| *number).min_by_key(|number| number.abs_diff(self.line))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remark {
    /// 短代號，命令列用它指定
    pub id: String,
    #[serde(flatten)]
    pub place: Place,
    pub body: String,
    pub state: State,
    /// Unix 秒
    pub created: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Remarks {
    pub version: u32,
    /// repo（或 worktree）的根目錄 → 意見，舊的在前
    pub folders: BTreeMap<PathBuf, Vec<Remark>>,
}

/// 用代號（或它的開頭）找；不唯一或找不到都是錯誤
pub fn find<'all>(all: &'all mut [Remark], prefix: &str) -> Outcome<&'all mut Remark> {
    let mut matching = all.iter_mut().filter(|one| !prefix.is_empty() && one.id.starts_with(prefix));
    match (matching.next(), matching.next()) {
        (Some(one), None) => Ok(one),
        (None, _) => Err(Problem::Refused(trf!("No comment {prefix}", prefix))),
        (Some(_), Some(_)) => Err(Problem::Refused(trf!("{prefix} matches more than one; give more of it", prefix))),
    }
}

#[derive(Debug, Clone)]
pub struct RemarkFile {
    path: PathBuf,
    lock: PathBuf,
}

impl RemarkFile {
    pub const fn new(path: PathBuf, lock: PathBuf) -> Self {
        Self { path, lock }
    }

    pub fn load(&self) -> Outcome<Remarks> {
        file::load(&self.path)
    }

    pub fn update(&self, change: impl FnOnce(&mut Remarks) -> Outcome) -> Outcome {
        file::update(&self.path, &self.lock, |all: &mut Remarks| {
            all.version = VERSION;
            change(all)?;
            all.folders.retain(|_, remarks| !remarks.is_empty());
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Place;

    #[test]
    fn the_code_is_found_again_after_lines_move() {
        let place =
            Place { path: "a.rs".to_owned(), line: 2, code: vec!["b".to_owned(), "c".to_owned()], ..Place::default() };
        let numbered = |text: &'static str| -> Vec<(usize, &str)> { (1..).zip(text.split(' ')).collect() };
        assert_eq!(place.find(&numbered("a b c d")), Some(2));
        assert_eq!(place.find(&numbered("x y a b c d")), Some(4));
        // 有兩處一樣時取近的
        assert_eq!(place.find(&numbered("b c x x x b c")), Some(1));
        // 那幾行被改掉了
        assert_eq!(place.find(&numbered("a b x c")), None);
        assert_eq!((place.label(), place.last()), ("a.rs:2-3".to_owned(), 3));
    }
}
