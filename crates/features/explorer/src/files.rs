//! 檔案樹：一次讀一個資料夾；只看改動或依名稱找時從路徑清單組出樹。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use ignore::WalkBuilder;

use super::relative::join;
use crate::git::changes::Status;

/// 依名稱找時最多列幾個檔案、最多走訪幾個項目
pub const MATCH_LIMIT: usize = 500;
const VISIT_LIMIT: usize = 200_000;
/// 不列的項目
const HIDDEN: [&str; 3] = [".git", ".jj", ".DS_Store"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// 相對檔案樹的根，以 `/` 分隔
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub directory: bool,
    pub expanded: bool,
    pub status: Option<Status>,
}

/// 每個改動的路徑與它的所有上層資料夾的狀態，資料夾取最要緊的
pub fn statuses<'path>(changed: impl IntoIterator<Item = (&'path str, Status)>) -> BTreeMap<String, Status> {
    let mut found: BTreeMap<String, Status> = BTreeMap::new();
    for (path, status) in changed {
        let mut current = Some(path);
        while let Some(one) = current {
            found.entry(one.to_owned()).and_modify(|old| *old = (*old).max(status)).or_insert(status);
            current = one.rsplit_once('/').map(|(parent, _)| parent);
        }
    }
    found
}

/// 一個資料夾的直接內容：資料夾在前，各自照名稱
pub fn children(root: &Path, parent: &str) -> Vec<(String, bool)> {
    let Ok(entries) = fs::read_dir(root.join(parent)) else {
        return Vec::new();
    };
    let mut found: Vec<(String, bool)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
            (!HIDDEN.contains(&name.as_str())).then_some((name, directory))
        })
        .collect();
    found.sort_by_cached_key(|(name, directory)| (!directory, name.to_lowercase()));
    found
}

/// 展開的資料夾照實際內容列出。`ignored` 回傳清單裡被忽略的路徑
pub fn tree(
    root: &Path,
    expanded: &BTreeSet<String>,
    statuses: &BTreeMap<String, Status>,
    ignored: &impl Fn(&[String]) -> Vec<String>,
) -> Vec<Entry> {
    let mut entries = Vec::new();
    descend(root, "", 0, None, expanded, statuses, ignored, &mut entries);
    entries
}

#[expect(clippy::too_many_arguments, reason = "遞迴時一路帶下去的狀態，包成型別不會比較清楚")]
fn descend(
    root: &Path,
    parent: &str,
    depth: usize,
    inherited: Option<Status>,
    expanded: &BTreeSet<String>,
    statuses: &BTreeMap<String, Status>,
    ignored: &impl Fn(&[String]) -> Vec<String>,
    entries: &mut Vec<Entry>,
) {
    let listed = children(root, parent);
    let paths: Vec<String> = listed.iter().map(|(name, _)| join(parent, name)).collect();
    let skipped: BTreeSet<String> =
        if inherited.is_some() { BTreeSet::new() } else { ignored(&paths).into_iter().collect() };
    for ((name, directory), path) in listed.into_iter().zip(paths) {
        // 被忽略的資料夾裡面全部都是忽略的
        let status = inherited
            .or_else(|| skipped.contains(&path).then_some(Status::Ignored))
            .or_else(|| statuses.get(&path).copied());
        let open = directory && expanded.contains(&path);
        entries.push(Entry { path: path.clone(), name, depth, directory, expanded: open, status });
        if open {
            let below = status.filter(|&one| one == Status::Ignored);
            descend(root, &path, depth.saturating_add(1), below, expanded, statuses, ignored, entries);
        }
    }
}

#[derive(Debug, Default)]
struct Node {
    children: BTreeMap<String, Self>,
}

fn flatten(node: &Node, parent: &str, depth: usize, statuses: &BTreeMap<String, Status>, entries: &mut Vec<Entry>) {
    let mut ordered: Vec<(&String, &Node)> = node.children.iter().collect();
    ordered.sort_by_cached_key(|(name, child)| (child.children.is_empty(), name.to_lowercase()));
    for (name, child) in ordered {
        let path = join(parent, name);
        let directory = !child.children.is_empty();
        let status = statuses.get(&path).copied();
        entries.push(Entry { path: path.clone(), name: name.clone(), depth, directory, expanded: directory, status });
        flatten(child, &path, depth.saturating_add(1), statuses, entries);
    }
}

/// 從檔案路徑清單組出全部展開的樹
pub fn from_paths<'path>(
    paths: impl IntoIterator<Item = &'path str>,
    statuses: &BTreeMap<String, Status>,
) -> Vec<Entry> {
    let mut top = Node::default();
    for path in paths {
        let mut node = &mut top;
        for part in path.split('/') {
            node = node.children.entry(part.to_owned()).or_default();
        }
    }
    let mut entries = Vec::new();
    flatten(&top, "", 0, statuses, &mut entries);
    entries
}

/// 路徑含 `filter`（不分大小寫）的檔案，照 `.gitignore` 略過。回傳的布林值代表被上限截掉
#[must_use]
pub fn find(root: &Path, filter: &str) -> (Vec<String>, bool) {
    let wanted = filter.to_lowercase();
    walk(root, MATCH_LIMIT, |path| path.to_lowercase().contains(&wanted))
}

/// 全部的檔案，照 `.gitignore` 略過；布林值代表檔案太多、沒有走完
#[must_use]
pub fn all(root: &Path) -> (Vec<String>, bool) {
    walk(root, VISIT_LIMIT, |_| true)
}

fn walk(root: &Path, limit: usize, wanted: impl Fn(&str) -> bool) -> (Vec<String>, bool) {
    let mut found = Vec::new();
    let walk = WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git" && entry.file_name() != ".jj")
        .build();
    for (visited, entry) in walk.filter_map(Result::ok).enumerate() {
        if visited >= VISIT_LIMIT || found.len() >= limit {
            return (found, true);
        }
        if entry.file_type().is_some_and(|kind| !kind.is_dir() && !kind.is_symlink())
            && let Ok(relative) = entry.path().strip_prefix(root)
        {
            let relative = relative.to_string_lossy().into_owned();
            if wanted(&relative) {
                found.push(relative);
            }
        }
    }
    (found, false)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;

    use super::{find, from_paths, statuses, tree};
    use crate::git::changes::Status;

    #[test]
    fn folders_take_the_strongest_status_inside() {
        let found = statuses([("a/b/new", Status::Untracked), ("a/c", Status::Modified), ("x", Status::Added)]);
        assert_eq!(found.get("a"), Some(&Status::Modified));
        assert_eq!(found.get("a/b"), Some(&Status::Untracked));
    }

    #[test]
    fn lists_only_expanded_folders() {
        let directory = tempfile::tempdir().unwrap();
        for file in ["b/inner/deep", "a.txt", ".git/x", "build/out"] {
            let path = directory.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        let expanded = BTreeSet::from(["b".to_owned()]);
        let ignored = |paths: &[String]| paths.iter().filter(|path| *path == "build").cloned().collect();
        let drawn: Vec<_> = tree(directory.path(), &expanded, &statuses([]), &ignored)
            .into_iter()
            .map(|entry| (entry.path, entry.status))
            .collect();
        let text = str::to_owned;
        assert_eq!(
            drawn,
            [(text("b"), None), (text("b/inner"), None), (text("build"), Some(Status::Ignored)), (text("a.txt"), None)]
        );
    }

    #[test]
    fn name_filter_builds_the_folders_above() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("src/deep")).unwrap();
        fs::write(directory.path().join("src/deep/Main.rs"), "").unwrap();
        fs::write(directory.path().join("other"), "").unwrap();
        let (found, truncated) = find(directory.path(), "main");
        let names: Vec<_> =
            from_paths(found.iter().map(String::as_str), &statuses([])).into_iter().map(|entry| entry.name).collect();
        assert_eq!((names, truncated), (vec!["src".to_owned(), "deep".to_owned(), "Main.rs".to_owned()], false));
    }
}
