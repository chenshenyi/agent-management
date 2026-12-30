//! commit 檢視上「在哪一問的期間做的」那顆標籤：在背景查，不耽誤 diff 出現。

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::super::{Load, load, next, with_window};
use super::Source;
use crate::actions::worktree::trace::{self, Made};
use crate::gui::Gui;
use crate::gui::dialogs::jump;
use crate::gui::ui::{AppWindow, CommitTrace};

thread_local! {
    /// 標籤現在指的是哪一段對話
    static SHOWN: RefCell<Option<Made>> = const { RefCell::new(None) };
}

fn put(gui: &Gui, made: Option<Made>) {
    with_window(gui, |window, _| {
        let chip = window.global::<CommitTrace<'_>>();
        chip.set_label(made.as_ref().map_or_else(SharedString::new, |one| one.label().into()));
        chip.set_openable(made.as_ref().is_some_and(|one| one.title.is_some()));
    });
    SHOWN.set(made);
}

/// 換了看的東西：上一個 commit 的標籤與還沒回來的結果都不要了
pub(super) fn forget(gui: &Gui) {
    next(gui, Load::Trace);
    put(gui, None);
}

/// 內容放上畫面之後：看的是 commit 就查它
pub(super) fn update(gui: &Gui) {
    let wanted = {
        let state = gui.inspector.borrow();
        let top = state.target.as_ref().and_then(|one| one.top.clone());
        match &state.viewing {
            Some(Source::Commit { hash, .. } | Source::CommitFile { hash, .. }) => top.zip(Some(hash.clone())),
            _ => None,
        }
    };
    let Some((top, hash)) = wanted else {
        return forget(gui);
    };
    // 查的內容在別的執行緒用，設定與 session 清單另外讀一份
    let context = gui.context.borrow().clone();
    load(gui, Load::Trace, move || trace::lookup(&context, &top, &hash), put);
}

pub(super) fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let opening = Rc::clone(gui);
    window.global::<CommitTrace<'_>>().on_open(move || {
        if let Some(made) = SHOWN.with_borrow(Clone::clone) {
            jump::open_turn(&opening, &made.session, made.turn);
        }
    });
}
