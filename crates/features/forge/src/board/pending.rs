//! 一個 repo 裡哪些 MR 要處理：有未讀的、等人 review 的、自己的要修改的。未讀用網站自己的紀錄，不另外記。

use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use super::{Board, Entry, text};
use crate::Forge;
use crate::api::Site;
use am_core::locale::tr;

/// 為什麼要處理；急的在前
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    /// 請使用者 review
    ReviewRequested,
    /// 自己的，有人要求修改
    ChangesRequested,
    /// 自己的，檢查失敗
    ChecksFailed,
    /// 網站上有未讀的通知；GitLab 是還沒做的待辦
    Unread,
    /// 還沒有人 review
    WaitingForReview,
}

impl Reason {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::ReviewRequested => tr("Waiting for your review"),
            Self::ChangesRequested => tr("Changes requested"),
            Self::ChecksFailed => tr("Checks failed"),
            Self::Unread => tr("Unread"),
            Self::WaitingForReview => tr("Waiting for a review"),
        }
    }

    #[must_use]
    pub const fn tone(self) -> &'static str {
        match self {
            Self::ReviewRequested => "warning",
            Self::ChangesRequested | Self::ChecksFailed => "danger",
            Self::Unread => "accent",
            Self::WaitingForReview => "",
        }
    }
}

/// 一則未讀：代號，與那個 MR 的網址、標題
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Unread {
    pub(super) id: String,
    pub(super) url: String,
    pub(super) reference: String,
    pub(super) title: String,
}

/// 把未讀的併進清單，再挑出要處理的；同一個 MR 只列一次
pub(super) fn settle(board: &mut Board, unread: Vec<Unread>) {
    let mut gone: Vec<Entry> = Vec::new();
    for one in unread {
        let open = board.requests.iter_mut().chain(&mut gone).find(|entry| entry.url == one.url);
        if let Some(entry) = open {
            if !entry.reasons.contains(&Reason::Unread) {
                entry.reasons.push(Reason::Unread);
            }
            entry.unread.push(one.id);
        } else {
            gone.push(Entry {
                reference: one.reference,
                title: one.title,
                url: one.url,
                tone: "muted",
                reasons: vec![Reason::Unread],
                unread: vec![one.id],
                ..Entry::default()
            });
        }
    }
    for one in &mut board.requests {
        one.reasons.sort_unstable();
    }
    let listed = board.requests.iter().filter(|one| !one.reasons.is_empty()).cloned();
    board.pending = listed.chain(gone).collect();
    // 一樣急的照原本的順序
    board.pending.sort_by_key(|one| one.reasons.first().copied());
}

/// 把一個 MR 的未讀標成已讀（GitLab 是把待辦做完）
///
/// # Errors
///
/// 工具沒登入、沒有權限或連不上。
pub fn read(directory: &Path, forge: Forge, entry: &Entry) -> Result<(), String> {
    let site = Site::here(directory, forge);
    entry.unread.iter().try_for_each(|id| {
        let (method, endpoint) = match forge {
            Forge::GitHub => ("PATCH", format!("notifications/threads/{id}")),
            Forge::GitLab => ("POST", format!("todos/{id}/mark_as_done")),
        };
        site.write(method, &endpoint, None).map(drop)
    })
}

/// 數字的代號，轉成文字
pub(super) fn number(value: &Value, key: &str) -> String {
    let found = value.get(key);
    found.and_then(Value::as_u64).map_or_else(|| text(value, key), |number| number.to_string())
}

#[cfg(test)]
mod tests {
    use super::{Reason, Unread, settle};
    use crate::board::{Board, Entry};

    #[test]
    fn each_mr_is_listed_once_with_the_most_urgent_first() {
        let entry = |url: &str, reasons: &[Reason]| Entry {
            url: url.to_owned(),
            reasons: reasons.to_vec(),
            ..Entry::default()
        };
        let mut board = Board {
            requests: vec![
                entry("quiet", &[]),
                entry("waits", &[Reason::WaitingForReview]),
                entry("asked", &[Reason::ReviewRequested]),
            ],
            ..Board::default()
        };
        let unread = |id: &str, url: &str| Unread {
            id: id.to_owned(),
            url: url.to_owned(),
            reference: "#9".to_owned(),
            title: "t".to_owned(),
        };
        settle(&mut board, vec![unread("1", "waits"), unread("2", "waits"), unread("3", "merged")]);
        let shown: Vec<(&str, &[Reason], usize)> =
            board.pending.iter().map(|one| (one.url.as_str(), one.reasons.as_slice(), one.unread.len())).collect();
        assert_eq!(
            shown,
            [
                ("asked", &[Reason::ReviewRequested][..], 0),
                ("waits", &[Reason::Unread, Reason::WaitingForReview][..], 2),
                ("merged", &[Reason::Unread][..], 1),
            ]
        );
        assert_eq!(board.rest().map(|one| one.url.as_str()).collect::<Vec<_>>(), ["quiet"]);
    }
}
