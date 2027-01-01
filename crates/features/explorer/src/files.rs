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

/// 只有一個子資料夾的要不要併成 `a/b` 一列
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compact {
    /// 一層一列
    Never,
    /// 只併展開著（本來就讀過）的；不在 git repo 裡時用，收著的資料夾不偷看（家目錄底下的會讓系統詢問授權）
    Expanded,
    /// 收著的、沒被忽略的也往下看
    Peek,
}

/// 展開的資料夾照實際內容列出。`ignored` 回傳清單裡被忽略的路徑。併起來的列的路徑是最裡面那一層
pub fn tree(
    root: &Path,
    expanded: &BTreeSet<String>,
    statuses: &BTreeMap<String, Status>,
    ignored: &impl Fn(&[String]) -> Vec<String>,
    compact: Compact,
) -> Vec<Entry> {
    let mut entries = Vec::new();
    descend(root, "", 0, None, &Reading { expanded, statuses, ignored, compact }, &mut entries);
    entries
}

/// 把 `path` 和它的每一層上層記成展開，再沿著「只有一個子資料夾」一路展開下去。
/// 併起來的列點一下就看得到內容，之後中間多了檔案、拆成幾列時也還開著
pub fn unfold(root: &Path, path: &str, expanded: &mut BTreeSet<String>) {
    let above = path.match_indices('/').filter_map(|(at, _)| path.get(..at));
    expanded.extend(above.chain([path]).map(str::to_owned));
    let mut current = path.to_owned();
    while let Some(child) = only_folder(root, &current) {
        current = join(&current, &child);
        expanded.insert(current.clone());
    }
}

/// `parent` 底下正好一個項目，而且是資料夾（不跟著 symlink）：它的名稱
fn only_folder(root: &Path, parent: &str) -> Option<String> {
    let mut entries = fs::read_dir(root.join(parent)).ok()?.filter_map(Result::ok).filter(|entry| {
        let name = entry.file_name();
        !HIDDEN.iter().any(|hidden| name.as_os_str() == *hidden)
    });
    match (entries.next(), entries.next()) {
        (Some(only), None) if only.file_type().is_ok_and(|kind| kind.is_dir()) => {
            Some(only.file_name().to_string_lossy().into_owned())
        }
        _ => None,
    }
}

struct Reading<'all, Ignored: Fn(&[String]) -> Vec<String>> {
    expanded: &'all BTreeSet<String>,
    statuses: &'all BTreeMap<String, Status>,
    ignored: &'all Ignored,
    compact: Compact,
}

/// 一個直接子項目：併到哪裡（不併就是它自己），那裡是不是被忽略的
struct Child {
    outer: String,
    deepest: String,
    directory: bool,
    skipped: bool,
}

impl<Ignored: Fn(&[String]) -> Vec<String>> Reading<'_, Ignored> {
    /// 一層一層往下併；同一層要問忽略與否的一次問完（每問一次跑一次 git）
    fn squash(&self, root: &Path, children: &mut [Child], inside_ignored: bool) {
        if self.compact == Compact::Never {
            return;
        }
        let mut active: Vec<usize> = (0..children.len()).collect();
        while !active.is_empty() {
            let mut found = Vec::new();
            active.retain(|&index| {
                let Some(child) = children.get(index).filter(|child| child.directory) else {
                    return false;
                };
                let read = self.expanded.contains(&child.deepest) || self.compact == Compact::Peek && !child.skipped;
                let Some(name) = read.then(|| only_folder(root, &child.deepest)).flatten() else {
                    return false;
                };
                found.push(join(&child.deepest, &name));
                true
            });
            if found.is_empty() {
                return;
            }
            let skipped: BTreeSet<String> =
                if inside_ignored { BTreeSet::new() } else { (self.ignored)(&found).into_iter().collect() };
            for (&index, deeper) in active.iter().zip(found) {
                if let Some(child) = children.get_mut(index) {
                    child.skipped |= skipped.contains(&deeper);
                    child.deepest = deeper;
                }
            }
        }
    }
}

fn descend<Ignored: Fn(&[String]) -> Vec<String>>(
    root: &Path,
    parent: &str,
    depth: usize,
    inherited: Option<Status>,
    reading: &Reading<'_, Ignored>,
    entries: &mut Vec<Entry>,
) {
    let listed = children(root, parent);
    let paths: Vec<String> = listed.iter().map(|(name, _)| join(parent, name)).collect();
    let skipped: BTreeSet<String> =
        if inherited.is_some() { BTreeSet::new() } else { (reading.ignored)(&paths).into_iter().collect() };
    let mut found: Vec<Child> = listed
        .iter()
        .zip(paths)
        .map(|(&(_, directory), path)| {
            let skipped = inherited.is_some() || skipped.contains(&path);
            Child { deepest: path.clone(), outer: path, directory, skipped }
        })
        .collect();
    reading.squash(root, &mut found, inherited.is_some());
    for (child, (name, _)) in found.into_iter().zip(listed) {
        // 併起來的名稱是外層的名稱接上裡面那幾層
        let below = child.deepest.strip_prefix(&child.outer).unwrap_or_default();
        let name = format!("{name}{below}");
        // 被忽略的資料夾裡面全部都是忽略的
        let status = inherited
            .or_else(|| child.skipped.then_some(Status::Ignored))
            .or_else(|| reading.statuses.get(&child.outer).copied());
        let open = child.directory && reading.expanded.contains(&child.deepest);
        let path = child.deepest;
        entries.push(Entry { path: path.clone(), name, depth, directory: child.directory, expanded: open, status });
        if open {
            let ignored_below = status.filter(|&one| one == Status::Ignored);
            descend(root, &path, depth.saturating_add(1), ignored_below, reading, entries);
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

    use super::{Compact, find, from_paths, statuses, tree, unfold};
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
        let drawn: Vec<_> = tree(directory.path(), &expanded, &statuses([]), &ignored, Compact::Never)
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
    fn single_folders_share_a_row_without_reading_ignored_or_unopened_ones() {
        let directory = tempfile::tempdir().unwrap();
        for file in ["a/b/c/one", "a/b/c/two", "build/deep/out", "keep/node/x"] {
            let path = directory.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        let ignored =
            |paths: &[String]| paths.iter().filter(|path| *path == "build" || *path == "keep/node").cloned().collect();
        let drawn = |expanded: &BTreeSet<String>, compact| -> Vec<String> {
            tree(directory.path(), expanded, &statuses([]), &ignored, compact)
                .into_iter()
                .map(|entry| format!("{} {} {}", entry.depth, entry.name, entry.path))
                .collect()
        };
        let mut expanded = BTreeSet::new();
        assert_eq!(drawn(&expanded, Compact::Peek), ["0 a/b/c a/b/c", "0 build build", "0 keep/node keep/node"]);
        // 不在 git repo 裡：收著的不偷看
        assert_eq!(drawn(&expanded, Compact::Expanded), ["0 a a", "0 build build", "0 keep keep"]);
        unfold(directory.path(), "a", &mut expanded);
        let opened = ["0 a/b/c a/b/c", "1 one a/b/c/one", "1 two a/b/c/two", "0 build build", "0 keep keep"];
        assert_eq!(drawn(&expanded, Compact::Expanded), opened);
        // 中間多了檔案、拆成幾列時也還開著
        fs::write(directory.path().join("a/new"), "x").unwrap();
        assert_eq!(drawn(&expanded, Compact::Peek)[..3], ["0 a a", "1 b/c a/b/c", "2 one a/b/c/one"]);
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
