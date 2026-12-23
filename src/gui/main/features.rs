//! 把停用清單套到視窗上：藏掉移除的畫面、收掉還開著的；背景工作由各處照 `Context::enabled` 跳過。

use slint::ComponentHandle as _;

use super::super::ui::{AppWindow, DialogKind, Features};
use super::super::{Gui, addons, dialogs, web};
use super::conversation::goal;
use super::monitors::{attention, usage};

pub fn apply(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let features = window.global::<Features<'_>>();
    // 有自己畫面的 plugin
    macro_rules! show {
        ($($id:literal => $set:ident),+ $(,)?) => { $(features.$set(gui.enabled($id));)+ };
    }
    show! {
        "files" => set_files,
        "search" => set_search,
        "git" => set_git,
        "ai-commit" => set_ai_commit,
        "todo" => set_todo,
        "snapshots" => set_snapshots,
        "past" => set_past,
        "quote" => set_quote,
        "markdown" => set_markdown,
        "usage" => set_usage,
        "github" => set_github,
        "gitlab" => set_gitlab,
        "quick" => set_quick,
        "pueue" => set_pueue,
        "approval" => set_approval,
        "attention" => set_attention,
        "comments" => set_comments,
        "bookmarks" => set_bookmarks,
        "memory" => set_memory,
        "webview" => set_webview,
        "safari-cookies" => set_safari_cookies,
        "goal" => set_goal,
        "aside" => set_aside,
    }
    leave(gui, &window);
}

/// 移除之後收掉還開著的：它的頁面、對話框與還在做的事
fn leave(gui: &Gui, window: &AppWindow) {
    let page = window.get_page();
    if [("attention", attention::PAGE), ("usage", usage::PAGE)].iter().any(|(id, own)| page == *own && !gui.enabled(id))
    {
        window.set_page(0);
    }
    if !gui.enabled("webview") {
        web::close(gui, window);
    }
    if !gui.enabled("pick") {
        dialogs::set_pick(gui, false);
    }
    dialogs::jump::leave(gui, window);
    for (id, dialog) in [("context", DialogKind::Context), ("aside", DialogKind::Aside)] {
        if !gui.enabled(id) {
            dialogs::conversation::leave(window, &[dialog]);
        }
    }
    if !gui.enabled("goal") {
        goal::reset(window);
    }
    if !gui.enabled("awake") {
        // 放開 `caffeinate`
        addons::act(gui, "awake", "off");
    }
}
