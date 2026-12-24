//! 使用者看改動時在某幾行寫下的意見，存在 `comments.json`（XDG data）。
//! 除了行號也記著那幾行的內容：agent 改過之後行號會變，靠內容找回原來的地方。

use std::collections::BTreeMap;
use std::path::PathBuf;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use am_core::file;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 檔案格式版本（docs/formats.md）
const VERSION: u32 = 3;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// 還沒送出去
    #[default]
    Open,
    Sent,
    Resolved,
    /// AI review 找到的，使用者還沒說要不要留
    Suggested,
}

/// 請 AI review 看什麼
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// Mistakes that make the code do the wrong thing
    Bugs,
    /// Ways the change could be abused
    Security,
    /// Code that could be simpler, shorter or reuse what is there
    Cleanup,
}

impl Topic {
    pub const ALL: [Self; 3] = [Self::Bugs, Self::Security, Self::Cleanup];

    /// 命令列用的名稱
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bugs => "bugs",
            Self::Security => "security",
            Self::Cleanup => "cleanup",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bugs => tr("Find bugs"),
            Self::Security => tr("Find security problems"),
            Self::Cleanup => tr("Tidy up the code"),
        }
    }
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => tr("Not sent yet"),
            Self::Sent => tr("Sent"),
            Self::Resolved => tr("Resolved"),
            Self::Suggested => tr("Suggested"),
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
    /// 前一行與後一行；同樣的程式碼有好幾處時用來分辨
    pub around: (Option<String>, Option<String>),
}

/// 那幾行現在在哪裡
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    /// 第一行的行號
    pub line: usize,
    /// 只有這一處符合；不是的話只是離原本最近的
    pub sure: bool,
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

    /// 從 `lines`（行號、內容）取 `first` 到 `last` 行；中間缺了行是 `None`
    pub fn take(lines: &[(usize, &str)], path: &str, removed: bool, (first, last): (usize, usize)) -> Option<Self> {
        let text =
            |wanted: usize| lines.iter().find(|(number, _)| *number == wanted).map(|(_, text)| (*text).to_owned());
        let code: Vec<String> = (first..=last).map(text).collect::<Option<_>>()?;
        let around = (first.checked_sub(1).and_then(text), last.checked_add(1).and_then(text));
        (first > 0 && !code.is_empty()).then(|| Self { path: path.to_owned(), removed, line: first, code, around })
    }

    /// 現在在 `lines`（行號、內容）的哪裡：內容一樣的裡面，前後也一樣的優先，再取離原本行號最近的
    pub fn find(&self, lines: &[(usize, &str)]) -> Option<Found> {
        let count = self.code.len().max(1);
        let matches: Vec<(usize, bool)> = lines
            .windows(count)
            .enumerate()
            .filter(|(_, window)| window.iter().map(|(_, text)| *text).eq(self.code.iter().map(String::as_str)))
            .filter_map(|(index, window)| {
                let text = |at: usize| lines.get(at).map(|(_, text)| *text);
                let before = index.checked_sub(1).and_then(text);
                let after = text(index.saturating_add(count));
                let same = (before, after) == (self.around.0.as_deref(), self.around.1.as_deref());
                window.first().map(|(number, _)| (*number, same))
            })
            .collect();
        let alike = matches.iter().filter(|(_, same)| *same).count();
        let nearest = matches.iter().filter(|(_, same)| *same || alike == 0);
        let line = nearest.map(|(number, _)| *number).min_by_key(|number| number.abs_diff(self.line))?;
        Some(Found { line, sure: matches.len() == 1 || alike == 1 })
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
    /// AI review 找到的：那次看的是什麼。同一種再 review 一次時，還沒決定的換成新的
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<Topic>,
    /// 寫在 MR 上的：程式碼取自 MR 分支的哪個 commit
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// 放進哪一張核可的卡片送出；退回那張卡片時變回還沒送
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<String>,
    /// Unix 秒
    pub created: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Remarks {
    pub version: u32,
    /// repo（或 worktree）的根目錄 → 意見，舊的在前
    pub folders: BTreeMap<PathBuf, Vec<Remark>>,
    /// MR（`github.com/owner/repo#7`）→ 看它時寫下的意見；不管從哪個 checkout 看都是同一份
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub requests: BTreeMap<String, Vec<Remark>>,
}

impl Remarks {
    pub fn all_mut(&mut self) -> impl Iterator<Item = &mut Remark> {
        self.folders.values_mut().chain(self.requests.values_mut()).flatten()
    }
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
            all.requests.retain(|_, remarks| !remarks.is_empty());
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Place, Remarks, State};

    #[test]
    fn the_code_is_found_again_after_lines_move() {
        let numbered = |text: &'static str| -> Vec<(usize, &str)> { (1..).zip(text.split(' ')).collect() };
        let place = Place::take(&numbered("a b c d"), "a.rs", false, (2, 3)).unwrap();
        assert_eq!((place.label(), place.last()), ("a.rs:2-3".to_owned(), 3));
        let find = |text: &'static str| place.find(&numbered(text)).map(|found| (found.line, found.sure));
        assert_eq!(find("a b c d"), Some((2, true)));
        assert_eq!(find("x y a b c d"), Some((4, true)));
        // 有好幾處一樣：前後也一樣的那處；都不像時取近的，但不算確定
        assert_eq!(find("b c x x a b c d"), Some((6, true)));
        assert_eq!(find("b c x x x b c"), Some((1, false)));
        // 那幾行被改掉了
        assert_eq!(find("a b x c"), None);
        assert_eq!(Place::take(&numbered("a b"), "a.rs", false, (2, 3)), None);
    }

    /// 只有資料夾的舊檔案照樣讀得進來
    #[test]
    fn comments_from_before_reviews_are_still_read() {
        let old = r#"{"version":2,"folders":{"/w":[{"id":"a","place":{"path":"a.rs","line":1,"code":["x"],"around":[null,null]},"body":"b","state":"sent","created":1}]}}"#;
        let mut all: Remarks = serde_json::from_str(old).unwrap();
        assert!(all.requests.is_empty() && all.all_mut().all(|one| one.card.is_none() && one.state == State::Sent));
        assert_eq!(all.folders.len(), 1);
    }
}
