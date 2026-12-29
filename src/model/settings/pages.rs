//! 設定頁分成哪些分頁，與右側欄怎麼分組。

use std::iter;

use am_core::locale::{Msg, fixed, msg};

/// 設定頁的一組分頁（右側欄列出來的）：代號與名稱
#[derive(Debug, Clone, Copy)]
pub struct Group {
    pub id: &'static str,
    pub title: Msg,
    /// 底下的分頁；標題打開第一頁。空的是標題自己就是一頁
    pub pages: &'static [(&'static str, Msg)],
}

const fn group(id: &'static str, title: Msg, pages: &'static [(&'static str, Msg)]) -> Group {
    Group { id, title, pages }
}

pub const GROUPS: [Group; 7] = [
    group(
        "agent",
        fixed("Agent"),
        &[("run", msg("Background runs")), (ALLOWED, msg("Allowed actions")), ("commit", msg("Commit messages"))],
    ),
    group(
        "claude-code",
        fixed("Claude Code"),
        &[
            (CLAUDE_VERSION, msg("Version and sign-in")),
            (CLAUDE_PLUGINS, msg("Claude Code plugins")),
            (SKILLS, msg("Skills")),
            (MCP, msg("MCP servers")),
        ],
    ),
    group("opening", msg("Open with"), &[("terminal", msg("Terminal")), ("open", msg("Folders and files"))]),
    group(
        "workspaces",
        fixed("Workspaces"),
        &[("roots", msg("Imported folders")), ("worktree", fixed("Worktree")), ("merge", msg("Merge requests"))],
    ),
    group(
        PLUGIN_GROUP,
        fixed("Extensions"),
        &[
            ("core", msg("Core extensions")),
            ("hosting", msg("Git hosting")),
            ("highlight", msg("Syntax highlighting")),
            ("theme", msg("Themes")),
            ("locale", msg("Languages")),
            ("market", msg("Marketplaces")),
        ],
    ),
    group(SHORTCUTS, msg("Keyboard shortcuts"), &[]),
    group("about", msg("About"), &[]),
];

pub const PLUGIN_GROUP: &str = "plugins";
pub const ALLOWED: &str = "allowed";
pub const SHORTCUTS: &str = "shortcuts";
pub const CLAUDE_VERSION: &str = "claude-version";
pub const CLAUDE_PLUGINS: &str = "claude-plugins";
pub const SKILLS: &str = "claude-skills";
pub const MCP: &str = "claude-mcp";

/// 整頁屬於哪個 plugin：它移除時這一頁不列。照設定列的頁面另外看（`plugins::page_used`）
pub fn page_owner(page: &str) -> Option<&'static str> {
    if page == ALLOWED {
        return Some("allowed");
    }
    [CLAUDE_VERSION, CLAUDE_PLUGINS, SKILLS, MCP].contains(&page).then_some("claude-code")
}

/// 只在全域看得到的分頁；群組是底下全部都只在全域
pub fn is_global(page: &str) -> bool {
    GROUPS.iter().find(|group| group.id == page).map_or_else(
        || {
            matches!(page, "roots" | "merge")
                || page_owner(page).is_some()
                || GROUPS.iter().any(|group| group.id == PLUGIN_GROUP && holds(group, page))
        },
        |group| group.id == PLUGIN_GROUP || group.pages.iter().all(|(id, _)| is_global(id)),
    )
}

pub fn holds(group: &Group, page: &str) -> bool {
    group.pages.iter().any(|(id, _)| *id == page)
}

/// 全部分頁與群組的代號
pub fn page_ids() -> impl Iterator<Item = &'static str> {
    GROUPS.iter().flat_map(|group| iter::once(group.id).chain(group.pages.iter().map(|(id, _)| *id)))
}
