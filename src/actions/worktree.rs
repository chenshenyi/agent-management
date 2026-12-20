//! 匯入資料夾、掃描，以及 worktree 的新增、改掛、移除。

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use super::{Context, config, session};
use crate::model::session::Session;
use crate::model::workspace::scan::{self, Kind, Node};
use crate::model::workspace::tree::Snapshot;
use crate::system::config::Change;
use crate::system::git::{self, Worktree, snapshot};
use crate::system::problem::{Outcome, Problem};

const LOCATION: &str = "worktree.location";
const HOME_PREFIX: &str = "~/";

fn canonical(path: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(path).map_err(|error| Problem::io("開啟", path, &error))
}

pub fn add_root(context: &Context, path: &Path) -> Outcome {
    let path = canonical(path)?;
    context.workspace.update(|workspace| {
        if let Some(outer) = workspace.roots.iter().find(|root| path.starts_with(root)) {
            return Err(Problem::Refused(format!("已經包含在匯入的 {} 裡", outer.display())));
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
            Err(Problem::Refused(format!("沒有匯入 {}", path.display())))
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
            Err(problem) => snapshot.errors.push(format!("{}：{problem}", repository.display())),
        }
    }
    Ok(snapshot)
}

/// 同時最多跑幾個 `git`
const PARALLEL: usize = 8;

type Listed = (PathBuf, Outcome<Vec<Worktree>>);

fn list_all(repositories: &[PathBuf]) -> Vec<Listed> {
    let size = repositories.len().div_ceil(PARALLEL).max(1);
    thread::scope(|scope| {
        // 全部起好才開始等，寫成一條 iterator 會變成一個接一個
        let mut running = Vec::new();
        for chunk in repositories.chunks(size) {
            running.push(scope.spawn(move || chunk.iter().map(|one| (one.clone(), list_one(one))).collect::<Vec<_>>()));
        }
        running.into_iter().filter_map(|one| one.join().ok()).flatten().collect()
    })
}

/// 沒有 linked worktree 的 repo 讀 `HEAD` 就夠了，不用起 `git`：repo 很多時掃描才不會以分鐘計
fn list_one(repository: &Path) -> Outcome<Vec<Worktree>> {
    let linked = fs::read_dir(repository.join(".git").join("worktrees"));
    if linked.is_ok_and(|mut entries| entries.next().is_some()) {
        return git::worktrees(repository);
    }
    let head = repository.join(".git").join("HEAD");
    let content = fs::read_to_string(&head).map_err(|error| Problem::io("讀取", &head, &error))?;
    let branch = content.trim().strip_prefix("ref: refs/heads/").unwrap_or_default().to_owned();
    Ok(vec![Worktree { path: repository.to_path_buf(), branch }])
}

/// `directory` 所在 repo 的主要 checkout
pub fn main_checkout(directory: &Path) -> Outcome<PathBuf> {
    let first = git::worktrees(directory)?.into_iter().next();
    first.map(|worktree| worktree.path).ok_or_else(|| Problem::Refused("這裡不是 git repo".to_owned()))
}

fn resolve(context: &Context, repository: &Path, directory: &Path) -> PathBuf {
    directory
        .to_str()
        .and_then(|text| text.strip_prefix(HOME_PREFIX))
        .map_or_else(|| repository.join(directory), |rest| context.local.home.join(rest))
}

/// 新 worktree 會放在哪個資料夾
pub fn location(context: &Context, repository: &Path) -> Outcome<PathBuf> {
    let found = config::resolved(context, Some(repository))?;
    let value = found.config.worktree.location.as_str();
    let own = found.origins.get(LOCATION).is_some_and(|one| one == repository);
    if own && !value.is_empty() {
        return Ok(resolve(context, repository, Path::new(value)));
    }
    // 舊版記在 workspace.json 的、屬於這個 repo 自己的位置
    if let Some(directory) = context.workspace.load()?.worktree_directories.get(repository) {
        return Ok(resolve(context, repository, directory));
    }
    if value.is_empty() {
        return Ok(context.local.worktree_directory(repository));
    }
    let shared = resolve(context, repository, Path::new(value));
    // 多個 repo 繼承同一個絕對路徑時各用一層，分支同名才不會撞在一起
    Ok(match repository.file_name() {
        Some(name) if !shared.starts_with(repository) => shared.join(name),
        _ => shared,
    })
}

/// 改 repo 的預設位置（寫進它的資料夾設定檔）；`None` 回到繼承。只影響之後新增的
pub fn set_location(context: &Context, repository: &Path, directory: Option<&Path>) -> Outcome {
    let repository = main_checkout(repository)?;
    let values = directory.map(|one| vec![one.to_string_lossy().into_owned()]);
    config::set(context, &repository, &[Change { key: LOCATION.to_owned(), values, list: false }])?;
    context.workspace.update(|workspace| {
        workspace.worktree_directories.remove(&repository);
        Ok(())
    })
}

/// 分支名稱換成一層資料夾名稱
fn folder_name(branch: &str) -> String {
    branch.replace(['/', '\\'], "-")
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NewWorktree<'input> {
    pub branch: &'input str,
    /// 起點；空的時候，同一個 repo 的子 worktree 用父分支，其他用 repo 的 `HEAD`
    pub base: &'input str,
    /// 放在哪個資料夾；空的時候用 repo 的預設位置
    pub location: &'input str,
    pub parent: Option<&'input Path>,
}

/// 同一個 repo 的子 worktree 從父分支開；父節點不在 `worktrees` 裡（別的 repo 或沒有父節點）時沒有繼承的起點
pub fn inherited_base<'list>(worktrees: &'list [Worktree], parent: Option<&Path>) -> Option<&'list str> {
    let found = worktrees.iter().find(|worktree| Some(worktree.path.as_path()) == parent);
    found.map(|worktree| worktree.branch.as_str()).filter(|branch| !branch.is_empty())
}

pub fn add(context: &Context, repository: &Path, new: NewWorktree<'_>) -> Outcome<PathBuf> {
    let branch = new.branch.trim();
    if branch.is_empty() {
        return Err(Problem::Refused("分支名稱不可以是空的".to_owned()));
    }
    let repository = main_checkout(repository)?;
    let parent = new.parent.map(canonical).transpose()?;
    let directory = match new.location.trim() {
        "" => location(context, &repository)?,
        given => resolve(context, &repository, Path::new(given)),
    };
    let path = directory.join(folder_name(branch));
    if path.exists() {
        return Err(Problem::Refused(format!("{} 已經存在", path.display())));
    }
    if let Ok(inside) = directory.strip_prefix(&repository) {
        git::exclude(&repository, inside)?;
    }
    let base = match new.base.trim() {
        // 已經存在的分支直接取出，不套用預設的起點
        "" if git::branch_exists(&repository, branch) => None,
        "" => inherited_base(&git::worktrees(&repository)?, parent.as_deref()).map(str::to_owned),
        given => Some(given.to_owned()),
    };
    git::add_worktree(&repository, &path, branch, base.as_deref())?;
    let path = canonical(&path)?;
    context.workspace.update(|workspace| {
        // 同一個路徑以前移除過的關係不沿用
        workspace.parents.remove(&path);
        workspace.set_parent(&path, parent.as_deref()).map_err(Problem::Refused)
    })?;
    Ok(path)
}

pub fn set_parent(context: &Context, child: &Path, parent: Option<&Path>) -> Outcome {
    let child = canonical(child)?;
    if main_checkout(&child)? == child {
        return Err(Problem::Refused("repo 本身的位置照資料夾結構，不能改掛".to_owned()));
    }
    let parent = parent.map(canonical).transpose()?;
    if let Some(parent) = &parent
        && !git::worktrees(parent)?.iter().any(|worktree| worktree.path == *parent)
    {
        return Err(Problem::Refused(format!("{} 不是 worktree", parent.display())));
    }
    context.workspace.update(|workspace| workspace.set_parent(&child, parent.as_deref()).map_err(Problem::Refused))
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
        lines.push(format!("  …共 {} 項", items.len()));
    }
    lines
}

/// 移除 worktree 與開在裡面的 session，分支保留。`apply` 為假時只預覽
pub fn remove(context: &Context, path: &Path, apply: bool, force: bool) -> Outcome<Removal> {
    let path = canonical(path)?;
    let repository = main_checkout(&path)?;
    if repository == path {
        return Err(Problem::Refused("這是 repo 本身，不是可以移除的 worktree".to_owned()));
    }
    let workspace = context.workspace.load()?;
    let children: Vec<String> = workspace
        .parents
        .keys()
        .filter(|child| child.is_dir() && workspace.parent_of(child) == Some(&path))
        .map(|child| child.display().to_string())
        .collect();
    if !children.is_empty() {
        return Err(Problem::Refused(format!("先移除或改掛子 worktree：{}", children.join("、"))));
    }
    let inside: Vec<Session> =
        context.store.list()?.into_iter().filter(|session| session.directory.starts_with(&path)).collect();
    for one in &inside {
        if context.store.holder(&one.id)?.is_some() {
            return Err(Problem::Refused(format!("session「{}」還在使用這個 worktree", one.title)));
        }
    }
    let leftovers = git::leftovers(&path)?;
    let dirty = !leftovers.changes.is_empty();
    let mut lines = vec![format!("移除 worktree {}（分支保留）", path.display())];
    lines.extend(inside.iter().map(|one| format!("刪除 session「{}」的狀態、回報與快照", one.title)));
    lines.extend(listed("被 git 忽略的檔案會一起刪掉：".to_owned(), &leftovers.ignored));
    lines.extend(listed("未 commit 的改動：".to_owned(), &leftovers.changes));
    if apply {
        git::remove_worktree(&repository, &path, force)?;
        for one in &inside {
            // 資料夾已經不在，快照要從主要的 checkout 刪
            snapshot::delete(&repository, &one.id)?;
            session::remove(context, one)?;
        }
        context.workspace.update(|latest| {
            latest.parents.remove(&path);
            Ok(())
        })?;
    }
    Ok(Removal { lines, dirty })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::inherited_base;
    use crate::system::git::Worktree;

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
