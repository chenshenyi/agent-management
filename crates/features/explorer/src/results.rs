//! 搜尋結果攤平成列：平行（每個檔案一組）或樹狀（照資料夾）。

use std::collections::{BTreeMap, BTreeSet};

use super::outline::{Line, outline};
use super::search::{FileMatches, Match};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row<'result> {
    Folder {
        path: String,
        name: String,
        depth: usize,
        open: bool,
    },
    /// 平行列出時 `name` 是整個路徑
    File {
        path: &'result str,
        name: String,
        depth: usize,
        open: bool,
        count: usize,
    },
    Match {
        path: &'result str,
        depth: usize,
        found: &'result Match,
    },
}

fn push_file<'result>(
    rows: &mut Vec<Row<'result>>,
    file: &'result FileMatches,
    name: String,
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

/// `tree` 照資料夾列（[`outline`]），否則每個檔案一組；收合的資料夾與檔案用路徑記
#[must_use]
pub fn rows<'result>(results: &'result [FileMatches], tree: bool, collapsed: &BTreeSet<String>) -> Vec<Row<'result>> {
    let mut rows = Vec::new();
    if !tree {
        for file in results {
            push_file(&mut rows, file, file.path.clone(), 0, collapsed);
        }
        return rows;
    }
    let by_path: BTreeMap<&str, &FileMatches> = results.iter().map(|file| (file.path.as_str(), file)).collect();
    for Line { path, name, depth, open } in outline(by_path.keys().copied(), |path| collapsed.contains(path)) {
        match (open, by_path.get(path.as_str())) {
            (Some(open), _) => rows.push(Row::Folder { path, name, depth, open }),
            (None, Some(file)) => push_file(&mut rows, file, name, depth, collapsed),
            (None, None) => {}
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{Row, rows};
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
        assert_eq!(drawn(&rows(&results, false, &BTreeSet::new())), ["0:src/deep/a", "1:-", "0:top", "1:-"]);
        let all = ["0:src/deep", "1:a", "2:-", "0:top", "1:-"];
        assert_eq!(drawn(&rows(&results, true, &BTreeSet::new())), all);
        let collapsed = BTreeSet::from(["src/deep".to_owned()]);
        assert_eq!(drawn(&rows(&results, true, &collapsed)), ["0:src/deep", "0:top", "1:-"]);
    }
}
