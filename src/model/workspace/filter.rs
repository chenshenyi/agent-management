//! 側欄的篩選：搜尋字加上幾種條件，都符合的列留下來，連同它們的上層（資料夾）。
//! 傳進來的列要是全部展開的；留下的列都不再能收合。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::tree::{Item, Line, name};

/// 條件；同時開好幾個是「而且」
#[derive(Debug, Default, Clone)]
pub struct Only {
    /// 只留 repo（不含 worktree 與 session）
    pub repos: bool,
    /// 只留有 session 的資料夾、repo 與 worktree，以及那些 session
    pub sessions: bool,
    /// 資料夾、repo 與 worktree 的路徑要在每一組裡（待辦、plugin 的篩選）；其他的跟著它們所在的資料夾
    pub folders: Vec<BTreeSet<PathBuf>>,
}

impl Only {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        !self.repos && !self.sessions && self.folders.is_empty()
    }
}

/// 這一列的搜尋範圍：名稱、標籤、分支、資料夾名稱，其他的另外有 id
fn searchable(line: &Line) -> String {
    let folder = match &line.item {
        Item::Folder { path, .. } | Item::Repository { path } | Item::Worktree { path, .. } => name(path),
        Item::Session { id, .. } | Item::Opened { id, .. } => id.clone(),
        Item::Others => String::new(),
    };
    format!("{}\n{}\n{}\n{folder}", line.label, line.tag, line.branch).to_lowercase()
}

fn directory(item: &Item) -> Option<&Path> {
    match item {
        Item::Folder { path, .. } | Item::Repository { path } | Item::Worktree { path, .. } => Some(path),
        Item::Session { .. } | Item::Opened { .. } | Item::Others => None,
    }
}

/// 每一列的上一層：由深度用堆疊求出
fn parents(lines: &[Line]) -> Vec<Option<usize>> {
    let mut found = Vec::with_capacity(lines.len());
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        while stack.last().is_some_and(|&(_, depth)| depth >= line.depth) {
            stack.pop();
        }
        found.push(stack.last().map(|&(parent, _)| parent));
        stack.push((index, line.depth));
    }
    found
}

/// 有 session 直接掛在底下的列
fn with_sessions(lines: &[Line], parents: &[Option<usize>]) -> Vec<bool> {
    let mut has = vec![false; lines.len()];
    for (index, line) in lines.iter().enumerate() {
        let parent = parents.get(index).copied().flatten();
        if let (Item::Session { .. }, Some(slot)) = (&line.item, parent.and_then(|at| has.get_mut(at))) {
            *slot = true;
        }
    }
    has
}

/// 路徑在這一組裡；待辦記的是正規化的路徑，所以不一樣時再試正規化後的
fn contains(set: &BTreeSet<PathBuf>, path: &Path) -> bool {
    set.contains(path) || fs::canonicalize(path).is_ok_and(|real| set.contains(&real))
}

/// 只留下符合 `query`（名稱、標籤、分支、資料夾名稱，不分大小寫）與 `only` 的列和它們的上層；
/// 都沒有條件時原樣回傳
#[must_use]
pub fn apply(lines: Vec<Line>, query: &str, only: &Only) -> Vec<Line> {
    let query = query.trim().to_lowercase();
    if query.is_empty() && only.is_empty() {
        return lines;
    }
    let parents = parents(&lines);
    let has_sessions = with_sessions(&lines, &parents);
    // 資料夾的條件：session 看它所在的資料夾，所以由上往下記每一列過了沒有
    let mut folder_ok = vec![true; lines.len()];
    let mut keep = vec![false; lines.len()];
    for (index, line) in lines.iter().enumerate() {
        let parent_ok = parents.get(index).copied().flatten().and_then(|at| folder_ok.get(at).copied());
        let here = directory(&line.item)
            .map_or_else(|| parent_ok.unwrap_or(true), |path| only.folders.iter().all(|set| contains(set, path)));
        if let Some(slot) = folder_ok.get_mut(index) {
            *slot = here;
        }
        let is_session = matches!(line.item, Item::Session { .. });
        let matched = (query.is_empty() || searchable(line).contains(&query))
            && (!only.repos || matches!(line.item, Item::Repository { .. }))
            && (!only.sessions || is_session || has_sessions.get(index).copied().unwrap_or(false))
            && here;
        if matched {
            let mut current = Some(index);
            while let Some(at) = current {
                match keep.get_mut(at) {
                    Some(marked) if !*marked => *marked = true,
                    _ => break,
                }
                current = parents.get(at).copied().flatten();
            }
        }
    }
    lines
        .into_iter()
        .zip(keep)
        .filter_map(|(line, kept)| kept.then_some(Line { expandable: false, expanded: true, ..line }))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use super::{Item, Line, Only, apply};
    use crate::model::session::State;
    use crate::model::workspace::tree::Kin;

    #[test]
    fn filter_keeps_matches_with_their_ancestors() {
        let line = |label: &str, depth: usize| Line {
            item: Item::Others,
            label: label.to_owned(),
            tag: String::new(),
            depth,
            expandable: true,
            expanded: false,
            branch: String::new(),
            jj: String::new(),
            running: 0,
            attention: 0,
        };
        let lines = vec![line("root", 0), line("alpha", 1), line("deep", 2), line("beta", 1), line("other", 0)];
        let names = |found: Vec<Line>| found.into_iter().map(|one| one.label).collect::<Vec<_>>();
        assert_eq!(names(apply(lines.clone(), "DEEP", &Only::default())), ["root", "alpha", "deep"]);
        assert_eq!(names(apply(lines.clone(), "ta", &Only::default())), ["root", "beta"]);
        assert_eq!(names(apply(lines.clone(), "  ", &Only::default())).len(), 5);
        assert_eq!(apply(lines, "zzz", &Only::default()), []);
    }

    #[test]
    fn filter_also_looks_at_branches_and_folder_names() {
        let line = |label: &str, branch: &str, path: &str| Line {
            item: Item::Repository { path: PathBuf::from(path) },
            label: label.to_owned(),
            tag: String::new(),
            depth: 0,
            expandable: false,
            expanded: false,
            branch: branch.to_owned(),
            jj: String::new(),
            running: 0,
            attention: 0,
        };
        let lines = vec![line("alpha", "feature/x", "/w/one"), line("beta", "main", "/w/two-dir")];
        let names = |found: Vec<Line>| found.into_iter().map(|one| one.label).collect::<Vec<_>>();
        assert_eq!(names(apply(lines.clone(), "FEATURE", &Only::default())), ["alpha"]);
        assert_eq!(names(apply(lines, "two-dir", &Only::default())), ["beta"]);
    }

    fn tree() -> Vec<Line> {
        let line = |item: Item, label: &str, depth: usize| Line {
            item,
            label: label.to_owned(),
            tag: String::new(),
            depth,
            expandable: true,
            expanded: false,
            branch: String::new(),
            jj: String::new(),
            running: 0,
            attention: 0,
        };
        let repo = |path: &str| Item::Repository { path: PathBuf::from(path) };
        let session = |id: &str| Item::Session { id: id.to_owned(), state: State::Idle };
        vec![
            line(Item::Folder { path: PathBuf::from("/w"), root: true }, "w", 0),
            line(repo("/w/a"), "a", 1),
            line(session("s1"), "s1", 2),
            line(Item::Opened { kin: Kin::Page, id: "p1".to_owned() }, "docs page", 2),
            line(
                Item::Worktree {
                    repository: PathBuf::from("/w/a"),
                    path: PathBuf::from("/w/a-wt"),
                    branch: "x".into(),
                },
                "wt",
                2,
            ),
            line(repo("/w/b"), "b", 1),
            line(Item::Opened { kin: Kin::Terminal, id: "p2".to_owned() }, "b page", 2),
            line(Item::Folder { path: PathBuf::from("/w/notes"), root: false }, "notes", 1),
        ]
    }

    fn labels(found: Vec<Line>) -> Vec<String> {
        found.into_iter().map(|one| one.label).collect()
    }

    #[test]
    fn conditions_combine_with_and_and_keep_the_folders_above() {
        let only = |repos, sessions| Only { repos, sessions, ..Only::default() };
        assert_eq!(labels(apply(tree(), "", &only(true, false))), ["w", "a", "b"]);
        assert_eq!(labels(apply(tree(), "", &only(false, true))), ["w", "a", "s1"]);
        // 只有網頁的 repo 不算有 session
        assert_eq!(labels(apply(tree(), "", &only(true, true))), ["w", "a"]);
        assert_eq!(labels(apply(tree(), "docs", &Only::default())), ["w", "a", "docs page"]);
        assert_eq!(labels(apply(tree(), "b", &only(true, false))), ["w", "b"]);
    }

    #[test]
    fn folder_sets_decide_by_path_and_sessions_follow_their_folder() {
        let set = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<BTreeSet<_>>();
        let only = Only { folders: vec![set(&["/w/a", "/w/notes"])], ..Only::default() };
        assert_eq!(labels(apply(tree(), "", &only)), ["w", "a", "s1", "docs page", "notes"]);
        let both = Only { folders: vec![set(&["/w/a", "/w/b"]), set(&["/w/b"])], ..Only::default() };
        assert_eq!(labels(apply(tree(), "", &both)), ["w", "b", "b page"]);
    }
}
