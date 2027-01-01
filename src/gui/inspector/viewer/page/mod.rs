//! 中間欄裡不是檔案的頁：一個功能交的頁（例如一個 MR 的全部），與 MR 上的一串留言。都把 markdown 排版好再畫。

pub mod thread;

use std::sync::Arc;

use slint::{ComponentHandle as _, Model as _};

use super::{Source, current_languages, open};
use crate::gui::Gui;
use crate::gui::addons::tab;
use crate::gui::highlight::Languages;
use crate::gui::inspector::PAGE_VIEWER;
use crate::gui::main::conversation::reply::blocks;
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, Inspector, PageBody, PageText};

/// 打開 `name` 這個功能交的頁，並對它做 `action`
pub fn show(gui: &Gui, name: &str, action: String) {
    open(gui, Source::Page(name.to_owned()), 0);
    tab::open_page(gui, name, action);
}

/// 每一列的 markdown 排版好。內容沒變的不動，定時重讀時選到一半的字才留著；`again` 是換了主題，全部重排
pub fn fill(window: &AppWindow, languages: &Arc<Languages>, again: bool) {
    let rows = window.global::<Inspector<'_>>().get_page().rows;
    let page = window.global::<PageText<'_>>();
    let old = page.get_bodies();
    let same = |at: usize, text: &str| !again && old.row_data(at).is_some_and(|one| one.text == text);
    if old.row_count() == rows.row_count() && rows.iter().enumerate().all(|(at, row)| same(at, &row.body)) {
        return;
    }
    let made = rows.iter().enumerate().map(|(at, row)| match old.row_data(at) {
        Some(one) if same(at, &row.body) => one,
        _ => PageBody { blocks: list(blocks(&row.body, languages)), text: row.body },
    });
    page.set_bodies(list(made.collect()));
}

/// 中間欄正在看哪個功能的頁
pub fn shown(gui: &Gui) -> Option<String> {
    let front = gui.window.upgrade().is_some_and(|window| window.get_page() == PAGE_VIEWER);
    match &gui.inspector.borrow().viewing {
        Some(Source::Page(name)) if front => Some(name.clone()),
        _ => None,
    }
}

/// 內容換了
pub fn filled(gui: &Gui) {
    if let Some(window) = gui.window.upgrade() {
        fill(&window, &current_languages(gui), false);
    }
}
