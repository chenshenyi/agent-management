//! 搜尋結果攤平成列：平行（每個檔案一組）或樹狀（照資料夾）。

use std::collections::{BTreeMap, BTreeSet};

use super::files;
use super::search::{FileMatches, Match};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row<'result> {
    Folder { path: &'result str, name: &'result str, depth: usize, open: bool },
    File { path: &'result str, name: &'result str, depth: usize, open: bool, count: usize },
    Match { path: &'result str, depth: usize, found: &'result Match },
}

fn push_file<'result>(
    rows: &mut Vec<Row<'result>>,
    file: &'result FileMatches,
    name: &'result str,
    depth: usize,
    collapsed: &BTreeSet<String>,
) {
    let open = !collapsed.contains(&file.path);
    rows.push(Row::File { path: &file.path, name, depth, open, count: file.matches.len() });
    if open {
        let below = depth.saturating_add(1);
        rows.extend(file.matches.iter().map(|found| Row::Match { path: &file.path, depth: below, found }));
    }
}

/// `tree` 要用的資料夾結構；跟 `rows` 分開，列才能借用它的名稱
#[must_use]
pub fn folders(results: &[FileMatches]) -> Vec<files::Entry> {
    files::from_paths(results.iter().map(|file| file.path.as_str()), &BTreeMap::new())
}

/// `folders` 是空的時候平行列出；收合的資料夾與檔案用路徑記
#[must_use]
pub fn rows<'result>(
    results: &'result [FileMatches],
    folders: &'result [files::Entry],
    collapsed: &BTreeSet<String>,
) -> Vec<Row<'result>> {
    let mut rows = Vec::new();
    if folders.is_empty() {
        for file in results {
            push_file(&mut rows, file, &file.path, 0, collapsed);
        }
        return rows;
    }
    let by_path: BTreeMap<&str, &FileMatches> = results.iter().map(|file| (file.path.as_str(), file)).collect();
    // 收合中的資料夾深度：比它深的都不列
    let mut hidden: Option<usize> = None;
    for entry in folders {
        if hidden.is_some_and(|depth| entry.depth > depth) {
            continue;
        }
        hidden = None;
        if let Some(file) = by_path.get(entry.path.as_str()) {
            push_file(&mut rows, file, &entry.name, entry.depth, collapsed);
        } else {
            let open = !collapsed.contains(&entry.path);
            rows.push(Row::Folder { path: &entry.path, name: &entry.name, depth: entry.depth, open });
            if !open {
                hidden = Some(entry.depth);
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{Row, folders, rows};
    use crate::search::{FileMatches, Match};

    fn file(path: &str) -> FileMatches {
        let found =
            Match { line: 1, before: String::new(), found: "x".to_owned(), after: String::new(), replaced: None };
        FileMatches { path: path.to_owned(), matches: vec![found] }
    }

    fn drawn(rows: &[Row<'_>]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Folder { name, depth, .. } | Row::File { name, depth, .. } => format!("{depth}:{name}"),
                Row::Match { depth, .. } => format!("{depth}:-"),
            })
            .collect()
    }

    #[test]
    fn flat_and_tree_with_a_collapsed_folder() {
        let results = [file("src/deep/a"), file("top")];
        assert_eq!(drawn(&rows(&results, &[], &BTreeSet::new())), ["0:src/deep/a", "1:-", "0:top", "1:-"]);
        let tree = folders(&results);
        let all = ["0:src", "1:deep", "2:a", "3:-", "0:top", "1:-"];
        assert_eq!(drawn(&rows(&results, &tree, &BTreeSet::new())), all);
        let collapsed = BTreeSet::from(["src".to_owned()]);
        assert_eq!(drawn(&rows(&results, &tree, &collapsed)), ["0:src", "0:top", "1:-"]);
    }
}
