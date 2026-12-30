//! 匯入資料夾、掃描，以及 worktree 的新增、改掛、移除。

pub mod blame;
pub mod clean;
pub mod compare;
pub mod device;
pub mod discard;
pub mod hunks;
pub mod jj;
pub mod marks;
pub mod prepare;
pub mod repository;
pub mod restack;
pub mod trace;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use super::remark::ai;
use super::{Context, config, session};
use crate::model::session::Session;
use crate::model::workspace::scan::{self, Kind, Node};
use crate::model::workspace::tree::{self, Snapshot};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_git::snapshot::Uncommitted;
use am_git::jj::checkout as jj_checkout;
use am_git::{Worktree, snapshot};

fn canonical(path: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(path).map_err(|error| Problem::io(tr("open"), path, &error))
}

/// `directory` 在哪個 repo 或 worktree 裡；只看檔案，不執行 git
pub fn containing(directory: &Path) -> Option<PathBuf> {
    directory.ancestors().find(|one| one.join(".git").exists()).map(Path::to_path_buf)
}

/// `directory` 所屬的 worktree，與它在側欄掛在誰底下（沒改掛過的是自己的 repo；repo 本身沒有）
pub fn current(context: &Context, directory: &Path) -> Outcome<(PathBuf, Option<PathBuf>)> {
    let found = containing(&canonical(directory)?)
        .ok_or_else(|| Problem::Refused(tr("This folder is not in a git repo").to_owned()))?;
    let placed = context.workspace.load()?.parent_of(&found).map(Path::to_path_buf);
    let parent = placed.or_else(|| config::main_checkout(&found));
    Ok((found, parent))
}

pub fn add_root(context: &Context, path: &Path) -> Outcome {
    let path = canonical(path)?;
    context.workspace.update(|workspace| {
        if let Some(outer) = workspace.roots.iter().find(|root| path.starts_with(root)) {
            return Err(Problem::Refused(trf!("Already included in the imported {outer}", outer = outer.display())));
        }
        // 新的根包住舊的根時，舊的併進來
        workspace.roots.retain(|root| !root.starts_with(&path));
        workspace.roots.insert(path);
        Ok(())
    })
}

/// 只從清單拿掉，磁碟上的東西不動
pub fn remove_root(context: &Context, path: &Path) -> Outcome {
    // 資料夾已經不在時照原樣比對
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    context.workspace.update(|workspace| {
        if workspace.roots.remove(&path) {
            Ok(())
        } else {
            Err(Problem::Refused(trf!("{path} is not imported", path = path.display())))
        }
    })
}

fn repositories(node: &Node, found: &mut Vec<PathBuf>) {
    match &node.kind {
        Kind::Repository => found.push(node.path.clone()),
        Kind::Folder(children) => {
            for child in children {
                repositories(child, found);
            }
        }
    }
}

/// 匯入的資料夾裡全部的 repo（主要的 checkout）；掃不了的資料夾略過
pub fn all_repositories(context: &Context) -> Outcome<Vec<PathBuf>> {
    let mut found = Vec::new();
    for node in context.workspace.load()?.roots.iter().filter_map(|root| scan::scan(root).ok()) {
        repositories(&node, &mut found);
    }
    Ok(found)
}

/// 掃描所有匯入的資料夾與裡面 repo 的 worktree；個別失敗記在 `errors`
pub fn snapshot(context: &Context) -> Outcome<Snapshot> {
    let mut snapshot = Snapshot::default();
    for root in context.workspace.load()?.roots {
        match scan::scan(&root) {
            Ok(node) => snapshot.roots.push(node),
            Err(error) => snapshot.errors.push(error),
        }
    }
    let mut found = Vec::new();
    for root in &snapshot.roots {
        repositories(root, &mut found);
    }
    for (repository, listed) in list_all(&found) {
        match listed {
            Ok(worktrees) => drop(snapshot.worktrees.insert(repository, worktrees)),
            Err(problem) => {
                snapshot.errors.push(trf!("{repository}: {problem}", repository = repository.display(), problem));
            }
        }
    }
    mark_jj(context, &mut snapshot);
    Ok(snapshot)
}

/// jj 的 repo 標出來；主要 checkout 停在 detached HEAD 時用最近的 bookmark 當分支，MR 標籤才找得到
fn mark_jj(context: &Context, snapshot: &mut Snapshot) {
    // 先挑出來再分給各執行緒：路徑相鄰的 jj repo 才不會全擠在同一條
    let repositories: Vec<&PathBuf> = snapshot.worktrees.keys().filter(|one| jj_checkout(one)).collect();
    let found: Vec<(PathBuf, jj::Shown)> =
        parallel(&repositories, |one| jj::shown(context, one).map(|shown| ((*one).clone(), shown)))
            .into_iter()
            .flatten()
            .collect();
    for (repository, shown) in found {
        let main = snapshot.worktrees.get_mut(&repository).into_iter().flatten();
        if let Some(main) = main.into_iter().find(|one| one.path == repository && one.branch.is_empty()) {
            main.branch = shown.branch;
        }
        snapshot.jj.insert(repository, shown.note);
    }
}

/// 同時最多跑幾個 `git` 或 `jj`
const PARALLEL: usize = 8;

/// 分給最多 [`PARALLEL`] 條執行緒，結果照原本的順序
fn parallel<Input: Sync, Output: Send>(items: &[Input], each: impl Fn(&Input) -> Output + Sync) -> Vec<Output> {
    let size = items.len().div_ceil(PARALLEL).max(1);
    let each = &each;
    thread::scope(|scope| {
        // 全部起好才開始等，寫成一條 iterator 會變成一個接一個
        let mut running = Vec::new();
        for chunk in items.chunks(size) {
            running.push(scope.spawn(move || chunk.iter().map(each).collect::<Vec<_>>()));
        }
        running.into_iter().filter_map(|one| one.join().ok()).flatten().collect()
    })
}

type Listed = (PathBuf, Outcome<Vec<Worktree>>);

fn list_all(repositories: &[PathBuf]) -> Vec<Listed> {
    parallel(repositories, |one| (one.clone(), list_one(one)))
}

/// 沒有 linked worktree 的 repo 讀 `HEAD` 就夠了，不用起 `git`：repo 很多時掃描才不會以分鐘計
fn list_one(repository: &Path) -> Outcome<Vec<Worktree>> {
    let linked = fs::read_dir(repository.join(".git").join("worktrees"));
    if linked.is_ok_and(|mut entries| entries.next().is_some()) {
        return am_git::worktrees(repository);
    }
    let head = repository.join(".git").join("HEAD");
    let content = fs::read_to_string(&head).map_err(|error| Problem::io(tr("read"), &head, &error))?;
    let branch = content.trim().strip_prefix("ref: refs/heads/").unwrap_or_default().to_owned();
    Ok(vec![Worktree { path: repository.to_path_buf(), branch }])
}

/// `directory` 所在 repo 的主要 checkout
pub fn main_checkout(directory: &Path) -> Outcome<PathBuf> {
    let first = am_git::worktrees(directory)?.into_iter().next();
    first.map(|worktree| worktree.path).ok_or_else(|| Problem::Refused(tr("This is not a git repo").to_owned()))
}

/// 分支名稱換成一層資料夾名稱
fn folder_name(branch: &str) -> String {
    branch.replace(['/', '\\'], "-")
}

/// 還沒被用掉的資料夾：`a/b` 與 `a-b` 會換成同一個名稱，後來的加上編號
fn free_path(directory: &Path, name: &str) -> PathBuf {
    let first = directory.join(name);
    if !first.exists() {
        return first;
    }
    (2_u32..=u32::MAX)
        .map(|number| directory.join(format!("{name}-{number}")))
        .find(|path| !path.exists())
        .unwrap_or(first)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NewWorktree<'input> {
    pub branch: &'input str,
    /// 起點；空的時候，同一個 repo 的子 worktree 用父分支，其他用 repo 的 `HEAD`
    pub base: &'input str,
    pub parent: Option<&'input Path>,
    /// 開好之後放進去的未 commit 改動；`base` 要是它的 commit
    pub changes: Option<&'input Uncommitted>,
}

/// 同一個 repo 的子 worktree 從父分支開；父節點不在 `worktrees` 裡（別的 repo 或沒有父節點）時沒有繼承的起點
pub fn inherited_base<'list>(worktrees: &'list [Worktree], parent: Option<&Path>) -> Option<&'list str> {
    let found = worktrees.iter().find(|worktree| Some(worktree.path.as_path()) == parent);
    found.map(|worktree| worktree.branch.as_str()).filter(|branch| !branch.is_empty())
}

/// 開好的 worktree
#[derive(Debug)]
pub struct Added {
    pub path: PathBuf,
    /// 準備步驟沒做到的事；worktree 照樣能用
    pub notes: Vec<String>,
}

pub fn add(context: &Context, repository: &Path, new: NewWorktree<'_>) -> Outcome<Added> {
    let branch = new.branch.trim();
    if branch.is_empty() {
        return Err(Problem::Refused(tr("The branch name cannot be empty").to_owned()));
    }
    let repository = main_checkout(repository)?;
    let parent = new.parent.map(canonical).transpose()?;
    // 位置由本程式決定、平放：agent 的對話記在工作目錄底下，巢狀與順序只是側欄的排法，不搬動資料夾
    let directory = context.local.worktree_directory(&repository);
    let path = free_path(&directory, &folder_name(branch));
    // 家目錄本身是 repo 時，這個位置在 repo 裡面
    if let Ok(inside) = directory.strip_prefix(&repository) {
        am_git::exclude(&repository, inside)?;
    }
    let base = match new.base.trim() {
        // 已經存在的分支直接取出，不套用預設的起點
        "" if am_git::branch_exists(&repository, branch) => None,
        "" => inherited_base(&am_git::worktrees(&repository)?, parent.as_deref()).map(str::to_owned),
        given => Some(given.to_owned()),
    };
    am_git::add_worktree(&repository, &path, branch, base.as_deref())?;
    let path = canonical(&path)?;
    context.workspace.update(|workspace| {
        // 同一個路徑以前移除過的關係不沿用
        workspace.forget(&path);
        workspace.set_parent(&path, parent.as_deref()).map_err(Problem::Refused)
    })?;
    // 在準備步驟之前：它複製、產生的檔案不能占住改動要放的位置
    if let Some(changes) = new.changes {
        snapshot::carry(&path, changes).map_err(|problem| {
            let path = path.display();
            Problem::Fatal(trf!(
                "The worktree {path} was made, but the changes could not be copied: {problem}",
                path,
                problem
            ))
        })?;
    }
    let notes = prepare::run(context, &path).unwrap_or_else(|problem| vec![problem.to_string()]);
    Ok(Added { path, notes })
}

/// 側欄裡的一個位置
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spot {
    /// 掛在這個 worktree 或 repo 底下，排在最後；`None` 是自己的 repo
    Under(Option<PathBuf>),
    /// 跟這個 worktree 同一層，排在它前面
    Before(PathBuf),
    /// 跟這個 worktree 同一層，排在它後面
    After(PathBuf),
}

impl Spot {
    fn canonical(self) -> Outcome<Self> {
        Ok(match self {
            Self::Under(parent) => Self::Under(parent.as_deref().map(canonical).transpose()?),
            Self::Before(sibling) => Self::Before(canonical(&sibling)?),
            Self::After(sibling) => Self::After(canonical(&sibling)?),
        })
    }
}

/// 把 worktree 換到側欄的另一個位置（可以在別的 repo 底下）。磁碟上的資料夾不動
pub fn place(context: &Context, snapshot: &Snapshot, child: &Path, spot: Spot) -> Outcome {
    let child = canonical(child)?;
    let spot = spot.canonical()?;
    let missing =
        |path: &Path| Problem::Refused(trf!("{path} is not a worktree in the sidebar", path = path.display()));
    if snapshot.worktrees.contains_key(&child) {
        return Err(Problem::Refused(
            tr("The repo itself follows the folder structure and cannot be moved elsewhere").to_owned(),
        ));
    }
    let repository = snapshot
        .worktrees
        .iter()
        .find(|(_, all)| all.iter().any(|one| one.path == child))
        .map(|(repository, _)| repository.as_path())
        .ok_or_else(|| missing(&child))?;
    context.workspace.update(|workspace| {
        let before = workspace.clone();
        let levels = tree::children(snapshot, &before);
        let level_of = |sibling: &Path| {
            let found = levels.iter().find(|(_, level)| level.iter().any(|(_, one)| one.path == sibling));
            found.map(|(parent, _)| *parent).ok_or_else(|| missing(sibling))
        };
        let parent = match &spot {
            Spot::Under(None) => repository,
            Spot::Under(Some(parent)) => parent,
            Spot::Before(sibling) | Spot::After(sibling) if *sibling == child => return Ok(()),
            Spot::Before(sibling) | Spot::After(sibling) => level_of(sibling)?,
        };
        if !snapshot.worktrees.values().flatten().any(|one| one.path == parent) {
            return Err(missing(parent));
        }
        let siblings: Vec<&Path> = levels
            .get(parent)
            .into_iter()
            .flatten()
            .map(|(_, one)| one.path.as_path())
            .filter(|one| *one != child)
            .collect();
        let index_of = |sibling: &Path| siblings.iter().position(|one| *one == sibling).unwrap_or(siblings.len());
        let at = match &spot {
            Spot::Under(_) => siblings.len(),
            Spot::Before(sibling) => index_of(sibling),
            Spot::After(sibling) => index_of(sibling).saturating_add(1),
        };
        // 自己的 repo 是預設，不記
        let parent = (parent != repository).then_some(parent);
        workspace.place(&child, parent, &siblings, at).map_err(Problem::Refused)
    })
}

/// 清單最多列幾項
const LISTED: usize = 8;

/// 移除的預覽或結果
#[derive(Debug)]
pub struct Removal {
    pub lines: Vec<String>,
    /// 有未 commit 的改動，不帶 `force` 會被 git 拒絕
    pub dirty: bool,
}

fn listed(heading: String, items: &[String]) -> Vec<String> {
    if items.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![heading];
    lines.extend(items.iter().take(LISTED).map(|item| format!("  {item}")));
    if items.len() > LISTED {
        lines.push(trf!("  …{items} in total", items = items.len()));
    }
    lines
}

/// 資料夾實際放在 `path` 裡面的其他 worktree（手動開的或別的工具開的）。被 git 忽略時 `git worktree remove`
/// 不會提醒，連同沒 commit 的內容一起刪掉。只認得自己 repo 的、匯入範圍裡的與排過位置的，不逐一翻資料夾
fn nested(context: &Context, repository: &Path, path: &Path, scanned: &Snapshot) -> Outcome<BTreeSet<PathBuf>> {
    let own = am_git::worktrees(repository)?;
    let imported = scanned.worktrees.values().flatten().cloned();
    let arranged = context.workspace.load()?;
    let known = own.into_iter().chain(imported).map(|one| one.path);
    let known = known.chain(arranged.parents.into_keys()).chain(arranged.order);
    Ok(known.filter(|one| one != path && one.starts_with(path) && one.is_dir()).collect())
}

/// 移除 worktree 與開在裡面的 session，分支保留。`apply` 為假時只預覽
pub fn remove(context: &Context, path: &Path, apply: bool, force: bool) -> Outcome<Removal> {
    remove_known(context, path, (&snapshot(context)?, &context.store.list()?), apply, force)
}

/// 還有東西在裡面跑就不移除：session、準備步驟、AI review
fn refuse_busy(context: &Context, path: &Path, inside: &[&Session]) -> Outcome {
    for one in inside {
        if context.store.holder(&one.id)?.is_some() {
            return Err(Problem::Refused(trf!("Session “{title}” is still using this worktree", title = one.title)));
        }
    }
    if prepare::running(context, path) {
        return Err(Problem::Refused(
            tr("The setup command is still running in this worktree; wait for it or stop it first").to_owned(),
        ));
    }
    if ai::running(context, path) {
        return Err(Problem::Refused(
            tr("An AI review is still running in this worktree; wait for it or stop it first").to_owned(),
        ));
    }
    Ok(())
}

/// 剛掃描過的，與全部的 session
type Known<'read> = (&'read Snapshot, &'read [Session]);

/// 同上；給讀好的，一次看好幾個時不必每個都重讀。真的要移除（`apply`）時 session 要剛讀的：可能剛開了一個
fn remove_known(
    context: &Context,
    path: &Path,
    (known, sessions): Known<'_>,
    apply: bool,
    force: bool,
) -> Outcome<Removal> {
    let path = canonical(path)?;
    let repository = main_checkout(&path)?;
    if repository == path {
        return Err(Problem::Refused(tr("This is the repo itself, not a worktree that can be removed").to_owned()));
    }
    let workspace = context.workspace.load()?;
    let children: Vec<String> = workspace
        .parents
        .keys()
        .filter(|child| child.is_dir() && workspace.parent_of(child) == Some(&path))
        .map(|child| child.display().to_string())
        .collect();
    if !children.is_empty() {
        return Err(Problem::Refused(trf!(
            "Remove or move the child worktrees first: {children}",
            children = children.join(tr(", "))
        )));
    }
    let within: Vec<String> =
        nested(context, &repository, &path, known)?.iter().map(|one| one.display().to_string()).collect();
    if !within.is_empty() {
        let list = within.join(tr(", "));
        return Err(Problem::Refused(trf!(
            "There are other worktrees inside this folder that would be deleted with it; remove them first: {list}",
            list
        )));
    }
    let inside: Vec<&Session> = sessions.iter().filter(|session| session.directory.starts_with(&path)).collect();
    refuse_busy(context, &path, &inside)?;
    let leftovers = am_git::leftovers(&path)?;
    let dirty = !leftovers.changes.is_empty();
    let mut lines = vec![trf!("Remove worktree {path} (the branch stays)", path = path.display())];
    lines.extend(
        inside.iter().map(|one| trf!("Delete the state, report and snapshots of session “{title}”", title = one.title)),
    );
    lines.extend(listed(tr("Files ignored by git are deleted too:").to_owned(), &leftovers.ignored));
    lines.extend(listed(tr("Uncommitted changes:").to_owned(), &leftovers.changes));
    if apply {
        am_git::remove_worktree(&repository, &path, force)?;
        for one in &inside {
            // 資料夾已經不在，快照要從主要的 checkout 刪
            snapshot::delete(&repository, &one.id)?;
            session::remove(context, one)?;
        }
        context.workspace.update(|latest| {
            latest.forget(&path);
            Ok(())
        })?;
        prepare::forget(context, &path)?;
        ai::forget(context, &path)?;
    }
    Ok(Removal { lines, dirty })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{free_path, inherited_base};
    use am_git::Worktree;

    #[test]
    fn a_taken_folder_name_gets_a_number() {
        let root = tempfile::TempDir::new().unwrap();
        for expected in ["a-b", "a-b-2", "a-b-3"] {
            let path = free_path(root.path(), "a-b");
            assert_eq!(path, root.path().join(expected));
            fs::create_dir_all(path).unwrap();
        }
    }

    #[test]
    fn base_is_inherited_only_from_a_parent_in_the_same_repository() {
        let worktrees = [("/a", "feature"), ("/detached", "")]
            .map(|(path, branch)| Worktree { path: PathBuf::from(path), branch: branch.to_owned() });
        let cases = [(Some("/a"), Some("feature")), (Some("/detached"), None), (Some("/other"), None), (None, None)];
        for (parent, expected) in cases {
            assert_eq!(inherited_base(&worktrees, parent.map(Path::new)), expected, "{parent:?}");
        }
    }
}
