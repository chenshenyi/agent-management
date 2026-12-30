//! 跟 git 共用 repo 的 jj：分支那裡顯示什麼，與哪些 git 操作要擋下來。視窗與命令列共用。
//! 顯示是可以移除的 extension；擋下來是保護 repo，一直都在。

use std::path::Path;

use crate::actions::Context;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_git::{changes, jj};

/// 這個功能的 extension
pub const PLUGIN: &str = "jj";

/// 在 jj 的 detached HEAD 上拒絕，`command` 是改用的 jj 命令
pub fn refuse(top: &Path, command: &str) -> Outcome {
    if !jj::guarded(top) {
        return Ok(());
    }
    Err(Problem::Refused(trf!(
        "This is a jj repo on a detached HEAD, so doing this with git would tangle it. Use `{command}` instead",
        command
    )))
}

/// jj 的 checkout 在分支那裡顯示的
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// git 的分支，沒有就是最近的 bookmark；都沒有是空的
    pub branch: String,
    /// change id，讀不到時說明原因
    pub note: String,
    /// 找不到 `jj` 時是 `None`
    pub head: Option<jj::Head>,
}

/// 不是 jj 的 checkout 或 extension 移除了是 `None`
pub fn shown(context: &Context, top: &Path) -> Option<Shown> {
    if !context.enabled(PLUGIN) || !jj::checkout(top) {
        return None;
    }
    let head = jj::read(top);
    let mut branch = changes::branch(top);
    if branch.is_empty() {
        branch = head.as_ref().and_then(|one| one.bookmarks.first().cloned()).unwrap_or_default();
    }
    let note = head.as_ref().map_or_else(
        || tr("jj (install jj to see the bookmark and change id)").to_owned(),
        |one| format!("jj {}", one.change),
    );
    Some(Shown { branch, note, head })
}

/// 拿來查 MR 的分支：git 的分支；jj 停在 detached HEAD 時是最近的 bookmark
pub fn forge_branch(context: &Context, directory: &Path) -> String {
    let branch = changes::branch(directory);
    if !branch.is_empty() {
        return branch;
    }
    let top = am_git::toplevel(directory);
    top.and_then(|top| shown(context, &top)).map_or_default(|one| one.branch)
}
