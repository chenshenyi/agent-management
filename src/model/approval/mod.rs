//! 等使用者核可的項目，存在 `approvals.json`（XDG data）。

pub mod kind;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use am_core::file;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 檔案格式版本（docs/formats.md）
const VERSION: u32 = 1;
/// 處理過的最多留幾個，舊的先丟
const KEPT: usize = 200;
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
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => tr("Pending"),
            Self::Sending => tr("Sending"),
            Self::Done => tr("Completed"),
            Self::Failed => tr("Not sent"),
            Self::Rejected => tr("Sent back"),
        }
    }

    /// 還等著使用者
    pub const fn waiting(self) -> bool {
        matches!(self, Self::Pending | Self::Failed)
    }

    pub const fn handled(self) -> bool {
        matches!(self, Self::Done | Self::Rejected)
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
    pub squash: bool,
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
}

impl Item {
    /// 在 `directory` 看得到的：它自己、底下的資料夾，與底下 repo 的 worktree
    pub fn shown_in(&self, directory: &Path) -> bool {
        self.directory.starts_with(directory) || self.repository.as_ref().is_some_and(|one| one.starts_with(directory))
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
        let mut matching = self.items.iter_mut().filter(|one| !prefix.is_empty() && one.id.starts_with(prefix));
        match (matching.next(), matching.next()) {
            (Some(one), None) => Ok(one),
            (None, _) => Err(Problem::Refused(trf!("No approval item {prefix}", prefix))),
            (Some(_), Some(_)) => {
                Err(Problem::Refused(trf!("{prefix} matches more than one; give more of it", prefix)))
            }
        }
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

#[derive(Debug, Clone)]
pub struct ApprovalFile {
    path: PathBuf,
    lock: PathBuf,
}

impl ApprovalFile {
    pub const fn new(path: PathBuf, lock: PathBuf) -> Self {
        Self { path, lock }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Outcome<Approvals> {
        file::load(&self.path)
    }

    pub fn update(&self, change: impl FnOnce(&mut Approvals) -> Outcome) -> Outcome {
        file::update(&self.path, &self.lock, |all: &mut Approvals| {
            all.version = VERSION;
            change(all)?;
            all.trim();
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::kind::{SERVICES, find};
    use super::{Approvals, Item, SENDING_LIMIT, State};

    #[test]
    fn every_kind_has_its_own_name() {
        let names: Vec<String> = SERVICES
            .iter()
            .flat_map(|service| service.kinds.iter().map(|kind| format!("{}:{}", service.id, kind.id)))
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
        all.items.extend((1..=202).map(|id| item(id, State::Done)));
        all.trim();
        let ids: Vec<&str> = all.items.iter().take(3).map(|kept| kept.id.as_str()).collect();
        assert_eq!((all.items.len(), ids), (201, vec!["0", "3", "4"]));
    }
}
