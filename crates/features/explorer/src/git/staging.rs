//! Git 分頁的改動清單：分成衝突、已暫存、改動三區，攤平成列。每區可以平行或照資料夾列。

use std::collections::{BTreeMap, BTreeSet};

use super::changes::{Change, Status};
use crate::outline::{Line, outline};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    Conflicts,
    Staged,
    /// 尚未暫存的改動，含未追蹤
    Unstaged,
}

impl Area {
    /// 收合狀態用的鍵
    #[must_use]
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
pub enum Row {
    Header { area: Area, count: usize, open: bool },
    Folder { area: Area, key: String, path: String, name: String, depth: usize, open: bool },
    File { area: Area, path: String, name: String, depth: usize, status: Status },
}

fn tree(rows: &mut Vec<Row>, area: Area, found: &[(&str, Status)], closed: &BTreeSet<String>) {
    let statuses: BTreeMap<&str, Status> = found.iter().copied().collect();
    let key = |path: &str| format!("{}:{path}", area.key());
    for Line { path, name, depth, open } in outline(statuses.keys().copied(), |path| closed.contains(&key(path))) {
        if let Some(open) = open {
            rows.push(Row::Folder { area, key: key(&path), path, name, depth, open });
        } else if let Some(&status) = statuses.get(path.as_str()) {
            rows.push(Row::File { area, path, name, depth, status });
        }
    }
}

/// 空的區段不列；`closed` 是收合中的鍵（區段或 `區段:資料夾`）。平行列出時名稱是整個路徑
#[must_use]
pub fn rows(changes: &[Change], as_tree: bool, closed: &BTreeSet<String>) -> Vec<Row> {
    let mut rows = Vec::new();
    for area in [Area::Conflicts, Area::Staged, Area::Unstaged] {
        let found: Vec<(&str, Status)> =
            changes.iter().filter_map(|change| Some((change.path.as_str(), area.status(change)?))).collect();
        if found.is_empty() {
            continue;
        }
        let open = !closed.contains(area.key());
        rows.push(Row::Header { area, count: found.len(), open });
        if !open {
            continue;
        }
        if as_tree {
            tree(&mut rows, area, &found, closed);
        } else {
            rows.extend(found.into_iter().map(|(path, status)| Row::File {
                area,
                path: path.to_owned(),
                name: path.to_owned(),
                depth: 0,
                status,
            }));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{Row, rows};
    use crate::git::changes::{Change, Status};

    fn change(path: &str, staged: Option<Status>, unstaged: Option<Status>) -> Change {
        Change { path: path.to_owned(), original: None, staged, unstaged }
    }

    fn drawn(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Header { area, open, .. } => format!("{} {open}", area.key()),
                Row::Folder { name, depth, .. } => format!("{depth}:{name}/"),
                Row::File { name, depth, .. } => format!("{depth}:{name}"),
            })
            .collect()
    }

    #[test]
    fn sections_and_folders_can_be_closed() {
        let modified = Some(Status::Modified);
        let changes = [change("src/deep/a", modified, modified), change("top", None, modified)];
        let closed = BTreeSet::from(["staged".to_owned()]);
        assert_eq!(drawn(&rows(&changes, false, &closed)), ["staged false", "unstaged true", "0:src/deep/a", "0:top"]);
        let tree = ["staged false", "unstaged true", "0:src/deep/", "1:a", "0:top"];
        assert_eq!(drawn(&rows(&changes, true, &closed)), tree);
        let folder = BTreeSet::from(["unstaged:src/deep".to_owned()]);
        assert_eq!(
            drawn(&rows(&changes, true, &folder)),
            ["staged true", "0:src/deep/", "1:a", "unstaged true", "0:src/deep/", "0:top"]
        );
    }
}
