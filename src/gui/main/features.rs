//! 把停用清單套到視窗上：藏掉移除的畫面；背景工作由各處照 `Config::enabled` 跳過。

use slint::ComponentHandle as _;

use super::super::ui::{AppWindow, Features};
use super::super::{Gui, addons, web};
use super::monitors::attention::PAGE;
use crate::model::plugins;

/// 有自己畫面的 plugin；`apply` 照這個順序拆開
const IDS: [&str; 20] = [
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
    "github",
    "gitlab",
    "quick",
    "pueue",
    "approval",
    "attention",
    "comments",
    "bookmarks",
    "webview",
    "safari-cookies",
];

pub fn apply(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let (flags, awake) = {
        let config = &gui.context.borrow().config;
        let flags = IDS.map(|id| plugins::enabled(config, id));
        (flags, config.enabled("awake"))
    };
    let [
        files,
        search,
        git,
        ai_commit,
        todo,
        snapshots,
        past,
        quote,
        markdown,
        usage,
        github,
        gitlab,
        quick,
        pueue,
        approval,
        attention,
        comments,
        bookmarks,
        webview,
        safari_cookies,
    ] = flags;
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
    features.set_github(github);
    features.set_gitlab(gitlab);
    features.set_quick(quick);
    features.set_pueue(pueue);
    features.set_approval(approval);
    features.set_attention(attention);
    features.set_comments(comments);
    features.set_bookmarks(bookmarks);
    features.set_webview(webview);
    features.set_safari_cookies(safari_cookies);
    if !webview {
        web::close(gui, &window);
    }
    leave(gui, &window, attention, awake);
}

/// 移除之後收掉還開著的
fn leave(gui: &Gui, window: &AppWindow, attention: bool, awake: bool) {
    if !attention && window.get_page() == PAGE {
        window.set_page(0);
    }
    if !awake {
        // 移除後放開 `caffeinate`
        addons::act(gui, "awake", "off");
    }
}
