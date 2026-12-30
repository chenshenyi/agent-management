//! 匯入的資料夾裡有哪些 repo 與 worktree：側欄與命令列都從這裡讀。

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use super::jj;
use crate::actions::Context;
use crate::model::workspace::scan::{self, Kind, Node};
use crate::model::workspace::tree::Snapshot;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_git::Worktree;
use am_git::jj::checkout as jj_checkout;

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
