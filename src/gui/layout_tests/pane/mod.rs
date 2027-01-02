//! 右側欄：分頁列、疊在一起的功能，與各分頁的排版。

use am_plugin::{Field, Response};
use slint::{ComponentHandle as _, Model as _};

use crate::gui::addons;
use crate::gui::addons::tab::panes::{self, Shape};
use crate::gui::ui::{AppWindow, Inspector, Pane};

mod align;
mod approval;
mod graph;
mod inputs;
mod quick;
mod rows;
mod scroll;
mod stack;
pub(super) mod tabs;
mod tree;

/// 目前的分頁只有一個功能，改它的內容
pub(super) fn change<T>(window: &AppWindow, edit: impl FnOnce(&mut Pane) -> T) -> T {
    let page = window.global::<Inspector<'_>>();
    let id = page.get_external_tab().to_string();
    if panes::get(&page, &id).is_none() {
        panes::arrange(&page, &[Shape { id: id.clone(), title: id.clone(), open: true, weight: 1.0, drags: false }]);
    }
    let mut found = None;
    panes::edit(&page, &id, |pane| found = Some(edit(pane)));
    found.unwrap()
}

/// plugin 的回答放上畫面，欄位除外
pub(super) fn give(window: &AppWindow, response: &mut Response) {
    change(window, |pane| addons::rows::fill(pane, response));
}

pub(super) fn fields(window: &AppWindow, upper: Vec<Field>, below: Vec<Field>, fresh: bool) -> bool {
    change(window, |pane| addons::rows::fields(pane, upper, below, fresh))
}

pub(super) fn shown(window: &AppWindow) -> Pane {
    window.global::<Inspector<'_>>().get_panes().iter().next().unwrap_or_default()
}
