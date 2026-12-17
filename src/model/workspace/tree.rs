//! 把掃描結果、worktree、父子關係與 session 攤平成側欄的列。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::Workspace;
use super::scan::{Kind, Node};
use crate::model::session::{Session, State};
use crate::system::git::Worktree;

/// 「其他」群組的代號
pub const OTHERS: &str = "others";

/// 掃描一次的結果
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub roots: Vec<Node>,
    /// repo → 它的全部 worktree（含主要的 checkout）
    pub worktrees: BTreeMap<PathBuf, Vec<Worktree>>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Folder { path: PathBuf, root: bool },
    Repository { path: PathBuf },
    Worktree { repository: PathBuf, path: PathBuf, branch: String },
    Session { id: String, state: State },
    Others,
}

impl Item {
    /// 側欄裡辨認一列的代號
    pub fn key(&self) -> String {
        match self {
            Self::Folder { path, .. } | Self::Repository { path } | Self::Worktree { path, .. } => {
                format!("dir:{}", path.display())
            }
            Self::Session { id, .. } => format!("session:{id}"),
            Self::Others => OTHERS.to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub item: Item,
    pub label: String,
    /// 掛在別的 repo 底下的 worktree 標出自己的 repo
    pub tag: String,
    pub depth: usize,
    pub expandable: bool,
    pub expanded: bool,
    /// repo 是主要 checkout 現在的分支，worktree 是它的分支；其他是空的
    pub branch: String,
    /// 直接開在這個資料夾的 session：執行中（含在終端機）幾個、需要處理（等回覆、卡住、失敗）幾個
    pub running: usize,
    pub attention: usize,
}

fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

struct Builder<'data> {
    snapshot: &'data Snapshot,
    workspace: &'data Workspace,
    /// 工作目錄 → 開在那裡的 session，照清單原本的順序
    sessions: BTreeMap<&'data Path, Vec<(&'data Session, State)>>,
    /// 掃描到的全部 worktree
    known: BTreeSet<&'data Path>,
    collapsed: &'data BTreeSet<String>,
    /// 父 worktree → (repo, 子 worktree)
    children: BTreeMap<PathBuf, Vec<(&'data Path, &'data Worktree)>>,
    placed: BTreeSet<String>,
    lines: Vec<Line>,
    /// 收合中的祖先：底下的列照走（session 才算放過了）但不輸出
    hidden: usize,
}

impl<'data> Builder<'data> {
    fn line(&mut self, item: Item, label: String, tag: String, depth: usize, expandable: bool) -> bool {
        let expanded = !self.collapsed.contains(&item.key());
        if self.hidden == 0 {
            self.lines.push(Line {
                item,
                label,
                tag,
                depth,
                expandable,
                expanded,
                branch: String::new(),
                running: 0,
                attention: 0,
            });
        }
        expanded
    }

    /// 替剛放進去的那一列補上分支與 session 數（那一列被收合的上層擋住時沒有放，就不補）
    fn annotate(&mut self, branch: &str, directory: &Path) {
        if self.hidden != 0 {
            return;
        }
        let (mut running, mut attention) = (0, 0);
        for (_, state) in self.sessions.get(directory).into_iter().flatten() {
            match state {
                State::Running | State::InTerminal => running += 1,
                State::NeedsInput | State::Blocked | State::Failed => attention += 1,
                State::Done | State::NoReport | State::Interrupted | State::Idle => {}
            }
        }
        if let Some(line) = self.lines.last_mut() {
            branch.clone_into(&mut line.branch);
            line.running = running;
            line.attention = attention;
        }
    }

    fn sessions_in(&mut self, directory: &Path, depth: usize) {
        for (session, state) in self.sessions.get(directory).cloned().unwrap_or_default() {
            self.placed.insert(session.id.clone());
            let item = Item::Session { id: session.id.clone(), state };
            self.line(item, session.title.clone(), String::new(), depth, false);
        }
    }

    fn has_content(&self, directory: &Path) -> bool {
        self.children.contains_key(directory) || self.sessions.contains_key(directory)
    }

    fn inside(&mut self, expanded: bool, body: impl FnOnce(&mut Self)) {
        self.hidden += usize::from(!expanded);
        body(self);
        self.hidden -= usize::from(!expanded);
    }

    fn worktree(&mut self, repository: &'data Path, worktree: &'data Worktree, depth: usize, under: &Path) {
        let label = if worktree.branch.is_empty() { name(&worktree.path) } else { worktree.branch.clone() };
        let tag = if under == repository { String::new() } else { name(repository) };
        let item = Item::Worktree {
            repository: repository.to_path_buf(),
            path: worktree.path.clone(),
            branch: worktree.branch.clone(),
        };
        let expanded = self.line(item, label, tag, depth, self.has_content(&worktree.path));
        self.annotate(&worktree.branch, &worktree.path);
        self.inside(expanded, |builder| {
            builder.children_of(&worktree.path, depth + 1, repository);
            builder.sessions_in(&worktree.path, depth + 1);
        });
    }

    /// `under` 是父節點所屬的 repo
    fn children_of(&mut self, parent: &Path, depth: usize, under: &Path) {
        for (repository, worktree) in self.children.get(parent).cloned().unwrap_or_default() {
            self.worktree(repository, worktree, depth, under);
        }
    }

    fn node(&mut self, node: &'data Node, depth: usize, root: bool) {
        match &node.kind {
            Kind::Folder(children) => {
                let item = Item::Folder { path: node.path.clone(), root };
                let expandable = !children.is_empty() || self.has_content(&node.path);
                let expanded = self.line(item, name(&node.path), String::new(), depth, expandable);
                self.annotate("", &node.path);
                self.inside(expanded, |builder| {
                    for child in children {
                        builder.node(child, depth + 1, false);
                    }
                    builder.sessions_in(&node.path, depth + 1);
                });
            }
            Kind::Repository => self.repository(&node.path, depth),
        }
    }

    fn repository(&mut self, path: &'data Path, depth: usize) {
        let snapshot = self.snapshot;
        let workspace = self.workspace;
        let top: Vec<&Worktree> = snapshot
            .worktrees
            .get(path)
            .into_iter()
            .flatten()
            .filter(|worktree| worktree.path != path && self.shown_parent(workspace, &worktree.path).is_none())
            .collect();
        let item = Item::Repository { path: path.to_path_buf() };
        let expandable = !top.is_empty() || self.has_content(path);
        let expanded = self.line(item, name(path), String::new(), depth, expandable);
        let main_branch = snapshot
            .worktrees
            .get(path)
            .and_then(|all| all.iter().find(|one| one.path == path))
            .map_or("", |one| one.branch.as_str());
        self.annotate(main_branch, path);
        self.inside(expanded, |builder| {
            for worktree in top {
                builder.worktree(path, worktree, depth + 1, path);
            }
            builder.children_of(path, depth + 1, path);
            builder.sessions_in(path, depth + 1);
        });
    }

    /// 父節點不在畫面上（已移除或不在匯入範圍）時回到自己的 repo 底下
    fn shown_parent<'workspace>(&self, workspace: &'workspace Workspace, child: &Path) -> Option<&'workspace Path> {
        let parent = workspace.parent_of(child)?;
        self.known.contains(parent).then_some(parent)
    }
}

pub fn lines(
    snapshot: &Snapshot,
    workspace: &Workspace,
    sessions: &[(Session, State)],
    collapsed: &BTreeSet<String>,
) -> Vec<Line> {
    let mut by_directory: BTreeMap<&Path, Vec<(&Session, State)>> = BTreeMap::new();
    for (session, state) in sessions {
        by_directory.entry(&session.directory).or_default().push((session, *state));
    }
    let mut builder = Builder {
        snapshot,
        workspace,
        sessions: by_directory,
        known: snapshot.worktrees.values().flatten().map(|worktree| worktree.path.as_path()).collect(),
        collapsed,
        children: BTreeMap::new(),
        placed: BTreeSet::new(),
        lines: Vec::new(),
        hidden: 0,
    };
    for (repository, worktrees) in &snapshot.worktrees {
        for worktree in worktrees.iter().filter(|worktree| worktree.path != *repository) {
            if let Some(parent) = builder.shown_parent(workspace, &worktree.path) {
                builder.children.entry(parent.to_path_buf()).or_default().push((repository, worktree));
            }
        }
    }
    for root in &snapshot.roots {
        builder.node(root, 0, true);
    }
    // 不在樹上的 session 也要看得到
    let others: Vec<_> = sessions.iter().filter(|(session, _)| !builder.placed.contains(&session.id)).collect();
    if !others.is_empty() {
        let expanded = builder.line(Item::Others, "其他".to_owned(), String::new(), 0, true);
        builder.inside(expanded, |inner| {
            for (session, state) in others {
                let item = Item::Session { id: session.id.clone(), state: *state };
                inner.line(item, session.title.clone(), name(&session.directory), 1, false);
            }
        });
    }
    builder.lines
}

/// 只留下名稱（或標籤）含 `query` 的列與它們的上層，不分大小寫；`query` 空白時原樣回傳。
/// 傳進來的列要是全部展開的；留下的列都不再能收合
pub fn filter(lines: Vec<Line>, query: &str) -> Vec<Line> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return lines;
    }
    // 每一列的上一層：由深度用堆疊求出，符合的列沿著它往上標記，標過的就停，整體只走一遍
    let mut parents: Vec<Option<usize>> = Vec::with_capacity(lines.len());
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        while stack.last().is_some_and(|&(_, depth)| depth >= line.depth) {
            stack.pop();
        }
        parents.push(stack.last().map(|&(parent, _)| parent));
        stack.push((index, line.depth));
    }
    let mut keep = vec![false; lines.len()];
    for (index, line) in lines.iter().enumerate() {
        if line.label.to_lowercase().contains(&query) || line.tag.to_lowercase().contains(&query) {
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

    use super::{Snapshot, lines};
    use crate::model::session::{Session, State};
    use crate::model::workspace::Workspace;
    use crate::model::workspace::scan::{Kind, Node};
    use crate::system::git::Worktree;

    fn session(id: &str, directory: &str) -> (Session, State) {
        let session = Session {
            version: 2,
            id: id.to_owned(),
            title: id.to_owned(),
            directory: PathBuf::from(directory),
            created_at: String::new(),
        };
        (session, State::Done)
    }

    fn drawn(collapsed: &[&str]) -> Vec<String> {
        let repository = |path: &str| Node { path: PathBuf::from(path), kind: Kind::Repository };
        let worktree = |path: &str, branch: &str| Worktree { path: PathBuf::from(path), branch: branch.to_owned() };
        let mut snapshot = Snapshot {
            roots: vec![Node {
                path: PathBuf::from("/r"),
                kind: Kind::Folder(vec![repository("/r/api"), repository("/r/web")]),
            }],
            ..Snapshot::default()
        };
        snapshot.worktrees.insert("/r/api".into(), vec![worktree("/r/api", "main"), worktree("/w/api", "feature")]);
        snapshot.worktrees.insert("/r/web".into(), vec![worktree("/r/web", "main"), worktree("/w/web", "ui")]);
        let mut workspace = Workspace::default();
        workspace.parents.insert("/w/web".into(), "/w/api".into());
        let sessions = [session("child", "/w/web"), session("lost", "/elsewhere")];
        let collapsed: BTreeSet<String> = collapsed.iter().map(|&key| key.to_owned()).collect();
        lines(&snapshot, &workspace, &sessions, &collapsed)
            .into_iter()
            .map(|line| format!("{}{}{}", "  ".repeat(line.depth), line.label, line.tag))
            .collect()
    }

    #[test]
    fn child_worktree_nests_across_repositories() {
        let expected =
            ["r", "  api", "    feature", "      uiweb", "        child", "  web", "其他", "  lostelsewhere"];
        assert_eq!(drawn(&[]), expected);
    }

    #[test]
    fn collapsed_sessions_do_not_move_to_others() {
        assert_eq!(drawn(&["dir:/r/api"]), ["r", "  api", "  web", "其他", "  lostelsewhere"]);
    }

    #[test]
    fn filter_keeps_matches_with_their_ancestors() {
        use super::{Item, Line, filter};
        let line = |label: &str, depth: usize| Line {
            item: Item::Others,
            label: label.to_owned(),
            tag: String::new(),
            depth,
            expandable: true,
            expanded: false,
            branch: String::new(),
            running: 0,
            attention: 0,
        };
        let lines = vec![line("root", 0), line("alpha", 1), line("deep", 2), line("beta", 1), line("other", 0)];
        let names = |found: Vec<Line>| found.into_iter().map(|one| one.label).collect::<Vec<_>>();
        assert_eq!(names(filter(lines.clone(), "DEEP")), ["root", "alpha", "deep"]);
        assert_eq!(names(filter(lines.clone(), "ta")), ["root", "beta"]);
        assert_eq!(names(filter(lines.clone(), "  ")).len(), 5);
        assert_eq!(filter(lines, "zzz"), []);
    }
}
