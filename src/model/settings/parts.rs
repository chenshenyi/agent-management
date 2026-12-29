//! 設定頁的一頁裡怎麼分小節。

use super::{ALLOW, REQUIRES, Section, Setting};
use am_core::locale::{Msg, msg};

/// 一頁裡的一個小節；`title` 是 `None` 的那一頁不分
#[derive(Debug, Clone, Copy)]
pub struct Part {
    pub id: &'static str,
    pub page: &'static str,
    pub title: Option<Msg>,
}

const fn part(id: &'static str, page: &'static str, title: Option<Msg>) -> Part {
    Part { id, page, title }
}

/// 照這個順序由上往下排；`SETTINGS` 裡同一個小節的要放在一起
pub const PARTS: [Part; 11] = [
    part("terminal", "terminal", None),
    part("model", "run", Some(msg("Model"))),
    part("permission", "run", Some(msg("Permissions"))),
    part("limit", "run", Some(msg("When the quota runs out"))),
    part("advanced", "run", Some(msg("Advanced"))),
    part("open", "open", None),
    part("worktree", "worktree", Some(msg("New worktrees"))),
    part("status", "worktree", Some(msg("Status"))),
    part("merging", "merge", Some(msg("Approving a merge"))),
    part("hosts", "merge", Some(msg("Your own servers"))),
    part("commit", "commit", None),
];

impl Setting {
    /// 在哪個小節（[`PARTS`] 的代號）
    pub fn part(&self) -> &'static str {
        match self.key {
            "claude.model" | "claude.effort" => "model",
            "claude.permission_mode" | "claude.when_denied" | ALLOW => "permission",
            "claude.on_limit" => "limit",
            "worktree.statuses" => "status",
            REQUIRES => "merging",
            "gitlab.hosts" => "hosts",
            _ if self.section == Section::Run => "advanced",
            _ => self.section.page(),
        }
    }
}
