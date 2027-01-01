//! 跟 remote 往來：推送與拉取的命令、停在一半的合併。連網的命令只組出來，由呼叫的人限時執行。

use std::fs;
use std::path::Path;
use std::process::Command;

use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

use crate::{Track, changes, git, parse_tracking};

/// 目前分支與它的上游
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Upstream {
    pub branch: String,
    /// 跟本機記得的上游差多少；沒有上游是 `None`
    pub track: Option<Track>,
}

/// 停在一半、等使用者決定的合併
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halted {
    Merge,
    Rebase,
}

/// 停在一半的任何一種：[`Halted`] 之外再加上 cherry-pick 與 revert
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl Operation {
    /// git 的子命令
    #[must_use]
    pub const fn command(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry-pick",
            Self::Revert => "revert",
        }
    }
}

fn configured(top: &Path, key: &str) -> Option<String> {
    git(top, &["config", "--get", key]).ok().filter(|value| !value.is_empty())
}

/// 不連網
#[must_use]
pub fn upstream(top: &Path) -> Upstream {
    let branch = changes::branch(top);
    if branch.is_empty() {
        return Upstream::default();
    }
    let format = "--format=%(refname:short)%09%(upstream)%09%(upstream:track,nobracket)";
    let listed = git(top, &["for-each-ref", format, &format!("refs/heads/{branch}")]).unwrap_or_default();
    let track = parse_tracking(&listed).get(&branch).copied();
    Upstream { branch, track }
}

fn current(top: &Path) -> Outcome<String> {
    let branch = changes::branch(top);
    if branch.is_empty() {
        return Err(Problem::Refused(tr("No branch is checked out, so there is nothing to push or pull").to_owned()));
    }
    Ok(branch)
}

/// 分支設定的 remote，不然是 `origin`，再不然是第一個
pub(crate) fn remote_of(top: &Path, branch: &str) -> Outcome<String> {
    // `.` 是跟著本機的另一個分支
    let set = configured(top, &format!("branch.{branch}.remote")).filter(|name| name != ".");
    let names = git(top, &["remote"])?;
    let origin = names.lines().find(|name| *name == "origin").or_else(|| names.lines().next()).map(str::to_owned);
    set.or(origin).ok_or_else(|| Problem::Refused(tr("This repo has no remote").to_owned()))
}

/// 本機記得的、`branch` 推上去的那一版。看 remote 的同名分支而不是上游：從 `origin/main` 開出來的分支上游是 main
#[must_use]
pub fn pushed(top: &Path, branch: &str) -> Option<String> {
    let remote = remote_of(top, branch).ok()?;
    crate::commit_of(top, &format!("refs/remotes/{remote}/{branch}"))
}

/// 不會停下來問帳號密碼
pub(crate) fn command(top: &Path) -> Command {
    let mut command = paths::command("git");
    command.arg("-C").arg(top).env("GIT_TERMINAL_PROMPT", "0");
    command
}

/// 把目前分支推到 remote 的同名分支；不強推。沒有上游的順便設好。
/// 上游是別的名稱（例：從 `origin/main` 開出來的分支）時也只推同名的，不會推到那一個上
///
/// # Errors
///
/// 沒有切在分支上、沒有 remote，或 git 執行不了。
pub fn push(top: &Path) -> Outcome<Command> {
    let branch = current(top)?;
    let remote = remote_of(top, &branch)?;
    let mut made = command(top);
    made.arg("push");
    if configured(top, &format!("branch.{branch}.merge")).is_none() {
        made.arg("--set-upstream");
    }
    made.args(["--", &remote, &format!("refs/heads/{branch}:refs/heads/{branch}")]);
    Ok(made)
}

/// 更新本機記得的 `branches` 在 remote 上的那一版，不動本機的分支與檔案
///
/// # Errors
///
/// 沒有 remote，或 git 執行不了。
pub fn fetch(top: &Path, branches: &[&str]) -> Outcome<Command> {
    let remote = remote_of(top, branches.first().copied().unwrap_or_default())?;
    let mut made = command(top);
    made.args(["fetch", "--quiet", "--no-tags", "--", &remote]);
    made.args(branches.iter().map(|one| format!("+refs/heads/{one}:refs/remotes/{remote}/{one}")));
    Ok(made)
}

/// 抓單一個 commit（分支已經刪掉的 MR 用）
///
/// # Errors
///
/// 沒有 remote，或 `hash` 不是 commit 的 hash。
pub fn fetch_commit(top: &Path, hash: &str) -> Outcome<Command> {
    if hash.is_empty() || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(Problem::Refused(trf!("There is no commit {commit}", commit = hash)));
    }
    let remote = remote_of(top, "")?;
    let mut made = command(top);
    made.args(["fetch", "--quiet", "--no-tags", "--", &remote, hash]);
    Ok(made)
}

/// 拉取目前分支的上游；沒設上游時用 remote 的同名分支。合併或 rebase 照使用者的 git 設定，都沒設就合併
///
/// # Errors
///
/// 沒有切在分支上、沒有 remote、remote 沒有這個分支，或 git 執行不了。
pub fn pull(top: &Path) -> Outcome<Command> {
    let branch = current(top)?;
    let remote = remote_of(top, &branch)?;
    let upstream = configured(top, &format!("branch.{branch}.merge"))
        .filter(|_| configured(top, &format!("branch.{branch}.remote")).is_some_and(|name| name != "."));
    let known = || git(top, &["show-ref", "--verify", "--quiet", &format!("refs/remotes/{remote}/{branch}")]).is_ok();
    let source = match upstream {
        Some(name) => name,
        None if known() => format!("refs/heads/{branch}"),
        None => {
            return Err(Problem::Refused(tr("This branch is not on the remote yet; push it first").to_owned()));
        }
    };
    let chosen =
        ["pull.rebase", "pull.ff", &format!("branch.{branch}.rebase")].iter().any(|key| configured(top, key).is_some());
    let mut made = command(top);
    if !chosen {
        made.args(["-c", "pull.rebase=false"]);
    }
    made.args(["pull", "--no-edit", "--", &remote, &source]);
    Ok(made)
}

fn exists(top: &Path, name: &str) -> bool {
    git(top, &["rev-parse", "--git-path", name]).is_ok_and(|path| top.join(path).exists())
}

/// 有沒有停在一半的合併或 rebase
#[must_use]
pub fn halted(top: &Path) -> Option<Halted> {
    if exists(top, "rebase-merge") || exists(top, "rebase-apply") {
        Some(Halted::Rebase)
    } else {
        exists(top, "MERGE_HEAD").then_some(Halted::Merge)
    }
}

/// 停在一半的是什麼。rebase 途中也可能有 `CHERRY_PICK_HEAD`，所以先看 rebase
#[must_use]
pub fn unfinished(top: &Path) -> Option<Operation> {
    match halted(top) {
        Some(Halted::Rebase) => return Some(Operation::Rebase),
        Some(Halted::Merge) => return Some(Operation::Merge),
        None => {}
    }
    if exists(top, "CHERRY_PICK_HEAD") {
        return Some(Operation::CherryPick);
    }
    if exists(top, "REVERT_HEAD") {
        return Some(Operation::Revert);
    }
    // 好幾個 commit 的途中自己 commit 解完衝突，上面兩個檔案就沒了，但剩下的還在排隊
    let todo = git(top, &["rev-parse", "--git-path", "sequencer/todo"]).ok()?;
    let todo = fs::read_to_string(top.join(todo)).ok()?;
    Some(if todo.starts_with("revert") { Operation::Revert } else { Operation::CherryPick })
}

/// 沒有衝突、也沒有暫存任何東西：這一個 commit 套上去是空的
#[must_use]
pub fn nothing_to_apply(top: &Path) -> bool {
    git(top, &["diff", "--cached", "--quiet"]).is_ok()
        && git(top, &["diff", "--name-only", "--diff-filter=U"]).is_ok_and(|found| found.is_empty())
}

/// 放棄停在一半的操作，回到開始之前；已經解好的衝突也會丟掉
///
/// # Errors
///
/// 沒有停在一半的操作，或 git 回報失敗。
pub fn abort(top: &Path) -> Outcome<Operation> {
    let Some(operation) = unfinished(top) else {
        return Err(Problem::Refused(tr("There is no unfinished merge or rebase").to_owned()));
    };
    git(top, &[operation.command(), "--abort"])?;
    Ok(operation)
}

/// 衝突都解好、暫存之後接著做完 rebase；commit 訊息照原本的，不開編輯器。cherry-pick、revert 的在 `rewrite::resume`
#[must_use]
pub fn resume(top: &Path) -> Command {
    let mut made = command(top);
    made.args(["-c", "core.editor=true", "rebase", "--continue"]);
    made
}

/// 預設分支（`main`、`master`…）在本機認得的名稱，優先用 `origin/` 的
#[must_use]
pub fn default_branch(top: &Path) -> Option<String> {
    crate::default_candidates(top).find(|name| crate::commit_of(top, name).is_some())
}

/// `base` 之後 `tip` 多出來的 commit 訊息，新的在前
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn messages(top: &Path, base: &str, tip: &str) -> Outcome<String> {
    git(top, &["log", "--no-color", "--format=- %B", &format!("{base}..{tip}"), "--"])
}

/// `base` 之後 `tip` 多出來的 commit 的標題，不含合併的，新的在前
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn subjects(top: &Path, base: &str, tip: &str) -> Outcome<Vec<String>> {
    let range = format!("{base}..{tip}");
    let found = git(top, &["log", "--no-color", "--no-merges", "--format=%s", "--max-count=200", &range, "--"])?;
    Ok(found.lines().map(str::to_owned).collect())
}

/// 從分岔點到 `tip` 動到的檔案（`M<tab>路徑`）與改動
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn since(top: &Path, base: &str, tip: &str) -> Outcome<(String, String)> {
    let range = format!("{base}...{tip}");
    let common = ["-c", "core.quotepath=false", "diff", "--no-color", "--no-ext-diff", "-M"];
    let files = git(top, &[&common[..], &["--name-status", &range, "--"]].concat())?;
    let patch = git(top, &[&common[..], &changes::PREFIXES, &[range.as_str(), "--"]].concat())?;
    Ok((files, patch))
}
