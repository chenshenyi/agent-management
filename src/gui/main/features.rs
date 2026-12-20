//! 把停用清單套到視窗上：藏掉移除的畫面；背景工作由各處照 `Config::enabled` 跳過。

use slint::ComponentHandle as _;

use super::super::Gui;
use super::super::ui::{Features, Inspector};
use super::monitors::system;
use am_system::awake::AwakeMode;

/// 右側欄分頁（照分頁編號）各自的 plugin
pub const TABS: [&str; 5] = ["files", "search", "git", "todo", "snapshots"];

pub fn apply(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let (flags, awake) = {
        let config = &gui.context.borrow().config;
        let flags = [
            "files",
            "search",
            "git",
            "ai-commit",
            "todo",
            "snapshots",
            "past",
            "quote",
            "markdown",
            "usage",
            "system",
            "awake",
        ]
        .map(|id| config.enabled(id));
        (flags, config.enabled("awake"))
    };
    let [files, search, git, ai_commit, todo, snapshots, past, quote, markdown, usage, performance, awake_shown] =
        flags;
    let features = window.global::<Features<'_>>();
    features.set_files(files);
    features.set_search(search);
    features.set_git(git);
    features.set_ai_commit(ai_commit);
    features.set_todo(todo);
    features.set_snapshots(snapshots);
    features.set_past(past);
    features.set_quote(quote);
    features.set_markdown(markdown);
    features.set_usage(usage);
    features.set_system(performance);
    features.set_awake(awake_shown);
    if !awake {
        system::set_awake(gui, AwakeMode::Off);
    }
    // 正開著的分頁被移除：換到第一個還在的
    let inspector = window.global::<Inspector<'_>>();
    let shown = [files, search, git, todo, snapshots];
    let current = usize::try_from(inspector.get_tab()).unwrap_or_default();
    if !shown.get(current).copied().unwrap_or_default()
        && let Some(first) = shown.iter().position(|on| *on)
    {
        inspector.set_tab(i32::try_from(first).unwrap_or_default());
    }
}
