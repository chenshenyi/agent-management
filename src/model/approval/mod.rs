//! 等使用者核可的項目，存在 `approvals.json`（XDG data）。

pub mod edit;
pub mod kind;
pub mod part;
pub mod reply;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use super::quick::Definition;
use am_core::file;
use am_core::id::unique;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use edit::Edit;
use part::{Part, Pause};
use reply::{Link, Reply};

/// 檔案格式版本（docs/formats.md）
const VERSION: u32 = 12;
/// 處理過的最多留幾個，舊的先丟。每天幾十張提問時也留得住一個月
const KEPT: usize = 2000;
/// 送出最久花多久（秒）；超過還沒有結果代表送的那個行程已經不在了
pub const SENDING_LIMIT: i64 = 900;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Pending,
    /// 核可了，正在送出
    Sending,
    Done,
    /// 送出失敗，可以再核可一次
    Failed,
    Rejected,
    /// 還沒回答就被新的一張取代
    Replaced,
    /// 提出它的 agent 自己結案：不必再問了
    Resolved,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => tr("Pending"),
            Self::Sending => tr("Sending"),
            Self::Done => tr("Completed"),
            Self::Failed => tr("Not sent"),
            Self::Rejected => tr("Sent back"),
            Self::Replaced => tr("Replaced"),
            Self::Resolved => tr("No longer needed"),
        }
    }

    /// 還等著使用者
    pub const fn waiting(self) -> bool {
        matches!(self, Self::Pending | Self::Failed)
    }

    pub const fn handled(self) -> bool {
        matches!(self, Self::Done | Self::Rejected | Self::Replaced | Self::Resolved)
    }
}

/// 一份 review 的結論
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Only leave comments
    #[default]
    Comment,
    Approve,
    /// It should not be merged before the changes are made
    RequestChanges,
}

impl Verdict {
    pub const ALL: [Self; 3] = [Self::Comment, Self::Approve, Self::RequestChanges];

    /// 存檔與命令列用的名稱
    pub const fn name(self) -> &'static str {
        match self {
            Self::Comment => "comment",
            Self::Approve => "approve",
            Self::RequestChanges => "request-changes",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Comment => tr("Only comment"),
            Self::Approve => tr("Approve the MR"),
            Self::RequestChanges => tr("Request changes"),
        }
    }
}

/// 一份 review 裡留在程式碼上的一則
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Inline {
    pub path: String,
    /// 最後一行；只有一行時沒有 `start`
    pub line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<u32>,
    /// 被刪掉的行，行號是改之前的
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// 沒改過的行在改之前是第幾行；GitLab 兩個都要
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<u32>,
    /// 改名前的路徑；沒改名是空的
    #[serde(skip_serializing_if = "String::is_empty")]
    pub old_path: String,
    pub body: String,
}

impl Inline {
    /// `src/a.rs:12-14`
    pub fn label(&self) -> String {
        let first = self.start.map_or_else(String::new, |start| format!("{start}-"));
        let removed = if self.removed { tr(" (removed)") } else { "" };
        format!("{}:{first}{}{removed}", self.path, self.line)
    }
}

/// 核可之後送出的內容。使用者看到的就是這些，送出時不再加別的
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Content {
    pub title: String,
    pub body: String,
    /// MR、issue 的號碼、Jira 單號或 release 的 tag
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub branch: String,
    /// 要合併進的分支；空的是 repo 的預設
    #[serde(skip_serializing_if = "String::is_empty")]
    pub base: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub commit: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub project: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub issue_type: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub status: String,
    /// 留在程式碼某一行的 review 留言
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    pub draft: bool,
    /// 舊卡片的 squash；新的寫在 `method`
    pub squash: bool,
    /// 合併的方式與合併後要不要刪網站上的分支；沒寫的照 repo 的設定
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<kind::MergeWay>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete_branch: Option<bool>,
    /// 一份 review 的結論、留在程式碼上的意見，與那個 MR 在哪個 repo（`github.com/owner/repo`，空的是資料夾的 repo）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<Inline>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub repository: String,
    /// 要改的是哪一則留言（`am_forge::pull::notes` 的代號）或回覆哪一串（`am_forge::pull::talk` 的），與開始編輯時它（或內文）的內容
    #[serde(skip_serializing_if = "String::is_empty")]
    pub comment: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub before: String,
    /// 要讓 macOS 在視窗關著時跑的快速指令（代號在 `target`），提出時的內容
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quick: Option<Box<Definition>>,
    /// 驗收卡片附的圖片。存檔裡是 [`ApprovalFile::image_folder`] 底下的檔名；提出時是要複製進來的檔案
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    /// 提問的選項、可不可以選好幾個，與建議第幾個（從 1 起算）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub multi: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommend: Option<usize>,
    /// 選項的詳細說明：第幾個（從 1 起算）→ 說明
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub details: BTreeMap<usize, String>,
    /// 驗收的子項目或提問的小題，各自回答
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    /// 驗收卡片上使用者可以按來跑的指令、按鈕上的字（空的用預設）與最多跑幾秒。提出之後不能改
    #[serde(skip_serializing_if = "String::is_empty")]
    pub run: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub run_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_timeout: Option<u64>,
    /// 提出的人自己分的標籤
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// 開 issue 時網站上的標籤與里程碑（名稱）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub milestone: String,
    /// 新里程碑的到期日，`2026-01-31`
    #[serde(skip_serializing_if = "String::is_empty")]
    pub due: String,
    /// 對現有的 issue 或 MR 改什麼
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit: Option<Edit>,
}

impl Content {
    #[must_use]
    pub fn way(&self) -> Option<kind::MergeWay> {
        self.method.or_else(|| self.squash.then_some(kind::MergeWay::Squash))
    }

    /// 送出去的字全部接在一起：內容，再來是留在程式碼上的每一則
    pub fn whole(&self) -> String {
        let inline = self.comments.iter().map(|one| format!("{}\n{}", one.label(), one.body));
        // 改留言：看得到原本寫的
        let before = (!self.before.is_empty()).then(|| format!("{}\n{}", tr("Before this change:"), self.before));
        Some(self.body.clone())
            .filter(|body| !body.is_empty())
            .into_iter()
            .chain(inline)
            .chain(before)
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    /// 短代號，命令列用它指定
    pub id: String,
    /// 分類的全名，例：`github:pr`（[`kind::find`]）
    pub kind: String,
    /// 在哪個資料夾提出的（正規化過）；送出時在這裡執行
    pub directory: PathBuf,
    /// 它是別處的 worktree 時，主要 repo 的位置；看那個 repo 時也列出
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<PathBuf>,
    /// 提出它的 session；退回的原因交給它
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub content: Content,
    pub state: State,
    /// Unix 秒
    pub created: i64,
    /// 最後一次換狀態的時間
    pub changed: i64,
    /// 結果、失敗或退回的原因
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// 送出之後的網址
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// 使用者對提問、驗收的回答
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<Reply>,
    /// 使用者先放著，不算等著他
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<Pause>,
    /// 使用者回答之前追問過什麼
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub asked: Vec<String>,
    /// 它取代了哪一張、被哪一張取代
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
}

impl Item {
    /// 在 `directory` 看得到的：它自己、底下的資料夾，與底下 repo 的 worktree
    pub fn shown_in(&self, directory: &Path) -> bool {
        self.directory.starts_with(directory) || self.repository.as_ref().is_some_and(|one| one.starts_with(directory))
    }

    /// 等著使用者處理（暫緩的不算）
    pub const fn waiting(&self) -> bool {
        self.state.waiting() && self.paused.is_none()
    }

    /// 有幾個部分回答過了
    pub fn answered(&self) -> usize {
        let parts = self.reply.as_ref().map_or(&[][..], |reply| &reply.parts);
        parts.iter().take(self.content.parts.len()).filter(|one| one.answered()).count()
    }

    /// 送到一半行程就不在了：不知道送出了沒有
    pub fn settle(&mut self, now: i64) {
        if self.state == State::Sending && now.saturating_sub(self.changed) > SENDING_LIMIT {
            self.state = State::Failed;
            tr("It was interrupted while sending and may already have been sent; check the website before approving it again").clone_into(&mut self.note);
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Approvals {
    pub version: u32,
    pub items: Vec<Item>,
}

impl Approvals {
    /// 用代號（或它的開頭）找；不唯一或找不到都是錯誤
    pub fn find(&mut self, prefix: &str) -> Outcome<&mut Item> {
        let missing = || trf!("No approval item {prefix}", prefix);
        unique(&mut self.items, prefix, |one| &one.id, missing).map_err(Problem::Refused)
    }

    fn with_images(&self) -> BTreeSet<String> {
        self.items.iter().filter(|one| !one.content.images.is_empty()).map(|one| one.id.clone()).collect()
    }

    /// 處理過的只留最近的
    fn trim(&mut self) {
        let handled = self.items.iter().filter(|one| one.state.handled()).count();
        let mut extra = handled.saturating_sub(KEPT);
        self.items.retain(|one| {
            let drop = extra > 0 && one.state.handled();
            extra = extra.saturating_sub(usize::from(drop));
            !drop
        });
    }
}

impl file::Content for Approvals {
    fn settle(&mut self) {
        self.version = VERSION;
    }
}

/// `approvals.json`，與附的圖片
#[derive(Debug, Clone)]
pub struct ApprovalFile(file::Stored<Approvals>);

impl ApprovalFile {
    pub const fn new(path: PathBuf, lock: PathBuf) -> Self {
        Self(file::Stored::new(path, lock))
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// 這一項附的圖片放哪裡；項目從清單拿掉時一起刪
    pub fn image_folder(&self, id: &str) -> PathBuf {
        self.path().with_file_name("approval-images").join(id)
    }

    /// 附的圖片的完整位置
    pub fn images(&self, item: &Item) -> Vec<PathBuf> {
        let folder = self.image_folder(&item.id);
        item.content.images.iter().map(|name| folder.join(name)).collect()
    }

    pub fn load(&self) -> Outcome<Approvals> {
        self.0.load()
    }

    pub fn update(&self, change: impl FnOnce(&mut Approvals) -> Outcome) -> Outcome {
        let mut gone = BTreeSet::new();
        self.0.update(|all| {
            gone = all.with_images();
            change(all)?;
            all.trim();
            let kept = all.with_images();
            gone.retain(|id| !kept.contains(id));
            Ok(())
        })?;
        // 寫成功了才刪；刪不掉只是留下沒人看的圖
        for id in gone {
            drop(fs::remove_dir_all(self.image_folder(&id)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;

    use super::kind::{SERVICES, find};
    use super::{ApprovalFile, Approvals, Content, Inline, Item, SENDING_LIMIT, State};

    #[test]
    fn every_kind_has_its_own_name() {
        let names: Vec<String> = SERVICES
            .iter()
            .flat_map(|service| service.kinds().map(|(_, kind)| format!("{}:{}", service.id, kind.id)))
            .collect();
        assert_eq!(names.iter().collect::<BTreeSet<_>>().len(), names.len());
        for name in &names {
            let (service, kind) = find(name).unwrap();
            assert_eq!(format!("{}:{}", service.id, kind.id), *name);
        }
        assert!(find("github").is_none() && find("github:nope").is_none() && find("nope:pr").is_none());
    }

    #[test]
    fn a_worktree_elsewhere_is_listed_under_its_repository() {
        let own = Item { directory: "/w/api".into(), ..Item::default() };
        let linked = Item { directory: "/data/x".into(), repository: Some("/w/api".into()), ..Item::default() };
        for one in [&own, &linked] {
            assert!(one.shown_in(Path::new("/w")) && one.shown_in(Path::new("/w/api")));
            assert!(!one.shown_in(Path::new("/w/ap")) && !one.shown_in(Path::new("/other")));
        }
        assert!(linked.shown_in(Path::new("/data/x")));
    }

    #[test]
    fn an_abandoned_send_can_be_tried_again_and_old_history_is_dropped() {
        let mut one = Item { state: State::Sending, changed: 100, ..Item::default() };
        one.settle(100 + SENDING_LIMIT);
        assert_eq!(one.state, State::Sending);
        one.settle(101 + SENDING_LIMIT);
        assert!(one.state.waiting() && one.note.contains("may already have been sent"));

        let item = |id: usize, state| Item { id: id.to_string(), state, ..Item::default() };
        let mut all = Approvals::default();
        all.items.push(item(0, State::Pending));
        all.items.extend((1..=super::KEPT + 2).map(|id| item(id, State::Done)));
        all.trim();
        let ids: Vec<&str> = all.items.iter().take(3).map(|kept| kept.id.as_str()).collect();
        assert_eq!((all.items.len(), ids), (super::KEPT + 1, vec!["0", "3", "4"]));
    }

    #[test]
    fn pictures_go_with_the_item_however_it_leaves_the_list() {
        let root = tempfile::tempdir().unwrap();
        let file = ApprovalFile::new(root.path().join("approvals.json"), root.path().join("approvals.lock"));
        let pictured = |id: usize, state| {
            let content = Content { images: vec!["1.png".to_owned()], ..Content::default() };
            Item { id: id.to_string(), state, content, ..Item::default() }
        };
        file.update(|all| {
            all.items.extend((0..super::KEPT).map(|id| pictured(id, State::Done)));
            Ok(())
        })
        .unwrap();
        let folder = file.image_folder("0");
        fs::create_dir_all(&folder).unwrap();
        // 超過上限被丟掉的那一項
        file.update(|all| {
            all.items.push(pictured(super::KEPT, State::Done));
            Ok(())
        })
        .unwrap();
        assert!(!folder.exists() && file.load().unwrap().items.len() == super::KEPT);
    }

    #[test]
    fn cards_from_before_reviews_are_still_read_and_a_review_is_shown_whole() {
        let old = r#"{"version":1,"items":[{"id":"a","kind":"github:pr-comment","directory":"/w","content":{"body":"b","target":"7"},"state":"pending"}]}"#;
        let mut all: Approvals = serde_json::from_str(old).unwrap();
        let content = &mut all.items[0].content;
        assert_eq!((content.whole(), content.verdict), ("b".to_owned(), None));
        // 版本 2 之前沒有附圖
        assert_eq!(content.images, Vec::<String>::new());
        // 版本 9 之前沒有指令與標籤
        assert!(content.run.is_empty() && content.tags.is_empty());
        let line = |start, removed| Inline {
            path: "a.rs".to_owned(),
            line: 9,
            start,
            removed,
            body: "c".to_owned(),
            ..Inline::default()
        };
        content.comments = vec![line(Some(7), false), line(None, true)];
        let whole = content.whole();
        assert!(whole.starts_with("b\n\n") && whole.matches("a.rs").count() == 2 && whole.contains("7-9"), "{whole}");
    }
}
