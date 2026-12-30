//! 把掃描結果、worktree、父子關係與 session 攤平成側欄的列。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::Workspace;
use super::scan::{Kind, Node};
use crate::model::session::Session;
use crate::model::session::State;
use am_core::locale::tr;
use am_git::Worktree;

/// 「其他」群組的代號
pub const OTHERS: &str = "others";

/// 網頁、終端機那一列的代號開頭
pub const PAGE_PREFIX: &str = "web:";
pub const TERMINAL_PREFIX: &str = "terminal:";

/// 掃描一次的結果
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub roots: Vec<Node>,
    /// repo → 它的全部 worktree（含主要的 checkout）
    pub worktrees: BTreeMap<PathBuf, Vec<Worktree>>,
    /// 用 jj 管理的 repo → 分支旁邊要寫的字
    pub jj: BTreeMap<PathBuf, String>,
    pub errors: Vec<String>,
}

/// 跟 session 排在一起、點了在中間欄顯示的
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kin {
    Page,
    Terminal,
}

/// 開在一個資料夾裡的網頁或終端機
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub kin: Kin,
    pub id: String,
    pub label: String,
    pub directory: PathBuf,
}

impl Opened {
    fn item(&self) -> Item {
        Item::Opened { kin: self.kin, id: self.id.clone() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Folder {
        path: PathBuf,
        root: bool,
    },
    Repository {
        path: PathBuf,
    },
    Worktree {
        repository: PathBuf,
        path: PathBuf,
        branch: String,
    },
    Session {
        id: String,
        state: State,
    },
    /// 開著的網頁或終端機
    Opened {
        kin: Kin,
        id: String,
    },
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
            Self::Opened { kin: Kin::Page, id } => format!("{PAGE_PREFIX}{id}"),
            Self::Opened { kin: Kin::Terminal, id } => format!("{TERMINAL_PREFIX}{id}"),
            Self::Others => OTHERS.to_owned(),
        }
    }

    /// 磁碟上的位置；session、網頁這些沒有自己的
    pub const fn path(&self) -> Option<&PathBuf> {
        match self {
            Self::Folder { path, .. } | Self::Repository { path } | Self::Worktree { path, .. } => Some(path),
            Self::Session { .. } | Self::Opened { .. } | Self::Others => None,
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
    /// repo 用 jj 管理時的 change id 或說明；其他是空的
    pub jj: String,
    /// 直接開在這個資料夾的 session：執行中（含在終端機）幾個、需要處理（等回覆、卡住、失敗）幾個
    pub running: usize,
    pub attention: usize,
}

pub(super) fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// 父節點（worktree 或 repo）→ 掛在它底下的 (repo, worktree)，已照順序排好
type Children<'data> = BTreeMap<&'data Path, Vec<(&'data Path, &'data Worktree)>>;

/// 每個 worktree 掛在哪裡。父節點不在畫面上（已移除或不在匯入範圍）時回到自己的 repo 底下
pub fn children<'data>(snapshot: &'data Snapshot, workspace: &'data Workspace) -> Children<'data> {
    let known: BTreeSet<&Path> = snapshot.worktrees.values().flatten().map(|one| one.path.as_path()).collect();
    let mut found = Children::new();
    for (repository, worktrees) in &snapshot.worktrees {
        for worktree in worktrees.iter().filter(|one| one.path != *repository) {
            let parent = workspace.parent_of(&worktree.path).filter(|parent| known.contains(parent));
            found.entry(parent.unwrap_or(repository)).or_default().push((repository.as_path(), worktree));
        }
    }
    let ranks: BTreeMap<&Path, usize> =
        workspace.order.iter().enumerate().map(|(rank, path)| (path.as_path(), rank)).collect();
    for (parent, level) in &mut found {
        // 沒排過的：自己 repo 的在前，別的 repo 掛過來的在後
        level.sort_by_key(|(repository, worktree)| {
            (ranks.get(worktree.path.as_path()).copied().unwrap_or(usize::MAX), repository != parent)
        });
    }
    found
}

struct Builder<'data> {
    snapshot: &'data Snapshot,
    /// 工作目錄 → 開在那裡的 session，照清單原本的順序
    sessions: BTreeMap<&'data Path, Vec<(&'data Session, State)>>,
    /// 資料夾 → 開在那裡的網頁與終端機
    opened: BTreeMap<&'data Path, Vec<&'data Opened>>,
    collapsed: &'data BTreeSet<String>,
    children: Children<'data>,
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
                jj: String::new(),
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
                State::NeedsApproval | State::Failed | State::WaitingLimit | State::Asking | State::Planned => {
                    attention += 1;
                }
                State::Done | State::Interrupted | State::Idle => {}
            }
        }
        if let Some(line) = self.lines.last_mut() {
            branch.clone_into(&mut line.branch);
            line.running = running;
            line.attention = attention;
        }
    }

    /// 開在這個資料夾的 session，接著是網頁與終端機：畫面上是這張卡片的一部分，要排在子節點前面
    fn opened_in(&mut self, directory: &Path, depth: usize) {
        for (session, state) in self.sessions.get(directory).cloned().unwrap_or_default() {
            let item = Item::Session { id: session.id.clone(), state };
            self.placed.insert(item.key());
            self.line(item, session.title.clone(), String::new(), depth, false);
        }
        for one in self.opened.get(directory).cloned().unwrap_or_default() {
            let item = one.item();
            self.placed.insert(item.key());
            self.line(item, one.label.clone(), String::new(), depth, false);
        }
    }

    fn has_content(&self, directory: &Path) -> bool {
        self.children.contains_key(directory)
            || self.sessions.contains_key(directory)
            || self.opened.contains_key(directory)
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
            builder.opened_in(&worktree.path, depth + 1);
            builder.children_of(&worktree.path, depth + 1, repository);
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
                    builder.opened_in(&node.path, depth + 1);
                    for child in children {
                        builder.node(child, depth + 1, false);
                    }
                });
            }
            Kind::Repository => self.repository(&node.path, depth),
        }
    }

    fn repository(&mut self, path: &'data Path, depth: usize) {
        let snapshot = self.snapshot;
        let item = Item::Repository { path: path.to_path_buf() };
        let expandable = self.has_content(path);
        let expanded = self.line(item, name(path), String::new(), depth, expandable);
        let main_branch = snapshot
            .worktrees
            .get(path)
            .and_then(|all| all.iter().find(|one| one.path == path))
            .map_or("", |one| one.branch.as_str());
        self.annotate(main_branch, path);
        if let (0, Some(line), Some(note)) = (self.hidden, self.lines.last_mut(), snapshot.jj.get(path)) {
            note.clone_into(&mut line.jj);
        }
        self.inside(expanded, |builder| {
            builder.opened_in(path, depth + 1);
            builder.children_of(path, depth + 1, path);
        });
    }
}

/// 一列的所有上層（`Item::key`）；`lines` 是全部展開的樹
pub fn ancestors(lines: &[Line], key: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let Some(position) = lines.iter().position(|one| one.item.key() == key) else {
        return found;
    };
    let mut depth = usize::MAX;
    for line in lines.iter().take(position.saturating_add(1)).rev() {
        if line.depth < depth {
            if depth != usize::MAX {
                found.insert(line.item.key());
            }
            depth = line.depth;
        }
    }
    found
}

pub fn lines(
    snapshot: &Snapshot,
    workspace: &Workspace,
    sessions: &[(Session, State)],
    opened: &[Opened],
    collapsed: &BTreeSet<String>,
) -> Vec<Line> {
    let mut opened_in: BTreeMap<&Path, Vec<&Opened>> = BTreeMap::new();
    for one in opened {
        opened_in.entry(&one.directory).or_default().push(one);
    }
    let mut by_directory: BTreeMap<&Path, Vec<(&Session, State)>> = BTreeMap::new();
    for (session, state) in sessions {
        by_directory.entry(&session.directory).or_default().push((session, *state));
    }
    let mut builder = Builder {
        snapshot,
        sessions: by_directory,
        opened: opened_in,
        collapsed,
        children: children(snapshot, workspace),
        placed: BTreeSet::new(),
        lines: Vec::new(),
        hidden: 0,
    };
    for root in &snapshot.roots {
        builder.node(root, 0, true);
    }
    // 不在樹上的也要看得到
    let lost_sessions = sessions
        .iter()
        .map(|(one, state)| (Item::Session { id: one.id.clone(), state: *state }, one.title.clone(), &one.directory));
    let lost_opened = opened.iter().map(|one| (one.item(), one.label.clone(), &one.directory));
    let others: Vec<_> =
        lost_sessions.chain(lost_opened).filter(|(item, ..)| !builder.placed.contains(&item.key())).collect();
    if !others.is_empty() {
        let expanded = builder.line(Item::Others, tr("Other").to_owned(), String::new(), 0, true);
        builder.inside(expanded, |inner| {
            for (item, label, directory) in others {
                inner.line(item, label, name(directory), 1, false);
            }
        });
    }
    builder.lines
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use super::{Kin, Line, Opened, Snapshot, ancestors, lines};
    use crate::model::session::{Session, State};
    use crate::model::workspace::Workspace;
    use crate::model::workspace::scan::{Kind, Node};
    use am_git::Worktree;

    fn session(id: &str, directory: &str) -> (Session, State) {
        let session = Session {
            version: 2,
            id: id.to_owned(),
            title: id.to_owned(),
            directory: PathBuf::from(directory),
            created_at: String::new(),
            ..Session::default()
        };
        (session, State::Done)
    }

    fn built(collapsed: &[&str]) -> Vec<Line> {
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
        let page = |id: &str, directory: &str| Opened {
            kin: Kin::Page,
            id: id.to_owned(),
            label: format!("{id} page"),
            directory: PathBuf::from(directory),
        };
        lines(&snapshot, &workspace, &sessions, &[page("a", "/r/api"), page("b", "/gone")], &collapsed)
    }

    fn drawn(collapsed: &[&str]) -> Vec<String> {
        built(collapsed)
            .into_iter()
            .map(|line| format!("{}{}{}", "  ".repeat(line.depth), line.label, line.tag))
            .collect()
    }

    #[test]
    fn child_worktree_nests_across_repositories() {
        // 網頁排在子 worktree 前面，畫面上才在同一張卡片裡
        let expected = [
            "r",
            "  api",
            "    a page",
            "    feature",
            "      uiweb",
            "        child",
            "  web",
            "Other",
            "  lostelsewhere",
            "  b pagegone",
        ];
        assert_eq!(drawn(&[]), expected);
    }

    #[test]
    fn the_ancestors_of_a_row_are_the_ones_to_expand() {
        let all = built(&[]);
        let of = |key: &str| ancestors(&all, key).into_iter().collect::<Vec<_>>();
        assert_eq!(of("session:child"), ["dir:/r", "dir:/r/api", "dir:/w/api", "dir:/w/web"]);
        assert!(of("dir:/r").is_empty() && of("dir:/nowhere").is_empty());
    }

    #[test]
    fn collapsed_sessions_do_not_move_to_others() {
        assert_eq!(drawn(&["dir:/r/api"]), ["r", "  api", "  web", "Other", "  lostelsewhere", "  b pagegone"]);
    }
}
