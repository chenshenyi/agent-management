//! Git 分頁的改動清單：分成衝突、已暫存、改動三區，攤平成列。每區可以平行或照資料夾列。

use std::collections::{BTreeMap, BTreeSet};

use super::changes::{Change, Status};
use crate::model::inspect::find::files;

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
pub enum Row {
    Header { area: Area, count: usize, open: bool },
    Folder { area: Area, key: String, path: String, name: String, depth: usize, open: bool },
    File { area: Area, path: String, name: String, depth: usize, status: Status },
}

fn tree(rows: &mut Vec<Row>, area: Area, found: &[(&str, Status)], closed: &BTreeSet<String>) {
    // 未追蹤的巢狀 repo 路徑以 `/` 結尾，組樹時當成一個檔案
    let by_path: BTreeMap<&str, (&str, Status)> =
        found.iter().map(|&(path, status)| (path.trim_end_matches('/'), (path, status))).collect();
    // 收合中的資料夾深度：比它深的都不列
    let mut hidden: Option<usize> = None;
    for entry in files::from_paths(by_path.keys().copied(), &BTreeMap::new()) {
        if hidden.is_some_and(|depth| entry.depth > depth) {
            continue;
        }
        hidden = None;
        let files::Entry { path, name, depth, .. } = entry;
        if let Some(&(original, status)) = by_path.get(path.as_str()) {
            rows.push(Row::File { area, path: original.to_owned(), name, depth, status });
        } else {
            let key = format!("{}:{path}", area.key());
            let open = !closed.contains(&key);
            if !open {
                hidden = Some(depth);
            }
            rows.push(Row::Folder { area, key, path, name, depth, open });
        }
    }
}

/// 空的區段不列；`closed` 是收合中的鍵（區段或 `區段:資料夾`）。平行列出時名稱是整個路徑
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
    use crate::model::inspect::git::changes::{Change, Status};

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
        let tree = ["staged false", "unstaged true", "0:src/", "1:deep/", "2:a", "0:top"];
        assert_eq!(drawn(&rows(&changes, true, &closed)), tree);
        let folder = BTreeSet::from(["unstaged:src".to_owned()]);
        assert_eq!(
            drawn(&rows(&changes, true, &folder)),
            ["staged true", "0:src/", "1:deep/", "2:a", "unstaged true", "0:src/", "0:top"]
        );
    }
}
