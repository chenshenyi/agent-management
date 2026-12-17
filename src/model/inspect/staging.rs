//! Git 分頁的改動清單：分成衝突、已暫存、改動三區，攤平成列。

use std::collections::BTreeSet;

use super::changes::{Change, Status};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    Conflicts,
    Staged,
    /// 尚未暫存的改動，含未追蹤
    Unstaged,
}

impl Area {
    /// 收合狀態用的鍵
    pub const fn key(self) -> &'static str {
        match self {
            Self::Conflicts => "conflicts",
            Self::Staged => "staged",
            Self::Unstaged => "unstaged",
        }
    }

    fn status(self, change: &Change) -> Option<Status> {
        match self {
            Self::Conflicts if change.conflicted() => Some(Status::Conflict),
            Self::Staged => change.staged,
            Self::Unstaged if !change.conflicted() => change.unstaged,
            Self::Conflicts | Self::Unstaged => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row<'change> {
    Header { area: Area, count: usize, open: bool },
    File { area: Area, path: &'change str, status: Status },
}

/// 空的區段不列；`closed` 是收合中的鍵
pub fn rows<'change>(changes: &'change [Change], closed: &BTreeSet<String>) -> Vec<Row<'change>> {
    let mut rows = Vec::new();
    for area in [Area::Conflicts, Area::Staged, Area::Unstaged] {
        let found: Vec<(&str, Status)> =
            changes.iter().filter_map(|change| Some((change.path.as_str(), area.status(change)?))).collect();
        if found.is_empty() {
            continue;
        }
        let open = !closed.contains(area.key());
        rows.push(Row::Header { area, count: found.len(), open });
        if open {
            rows.extend(found.into_iter().map(|(path, status)| Row::File { area, path, status }));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{Area, Row, rows};
    use crate::model::inspect::changes::{Change, Status};

    fn change(path: &str, staged: Option<Status>, unstaged: Option<Status>) -> Change {
        Change { path: path.to_owned(), original: None, staged, unstaged }
    }

    #[test]
    fn closed_sections_keep_only_their_header() {
        let changes = [change("a", Some(Status::Modified), Some(Status::Modified))];
        let closed = BTreeSet::from(["staged".to_owned()]);
        assert_eq!(
            rows(&changes, &closed),
            [
                Row::Header { area: Area::Staged, count: 1, open: false },
                Row::Header { area: Area::Unstaged, count: 1, open: true },
                Row::File { area: Area::Unstaged, path: "a", status: Status::Modified },
            ]
        );
    }
}
