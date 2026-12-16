//! 移除 session：worktree 與狀態檔刪掉，分支與 Claude Code 的對話記錄保留。

use super::Context;
use crate::session::Session;
use crate::system::git;
use crate::system::problem::{Outcome, Problem};

/// 回傳要顯示的動作清單；`apply` 為假時只預覽
pub fn remove(context: &Context, session: &Session, apply: bool, force: bool) -> Outcome<Vec<String>> {
    if context.store.holder(&session.id)?.is_some() {
        return Err(Problem::Refused("這個 session 正在使用中，先停止它".to_owned()));
    }
    if apply {
        git::remove_worktree(&session.repository, &session.worktree, force)?;
        context.store.delete(&session.id)?;
    }
    Ok(vec![
        format!("移除 worktree {}", session.worktree.display()),
        format!("刪除 session {} 的狀態與回報", session.short_id()),
        format!("保留分支 {}", session.branch),
    ])
}
