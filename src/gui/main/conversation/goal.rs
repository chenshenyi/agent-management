//! 對話頁上的目標：目前的那一個，與送出時加上的完成條件。

use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use crate::actions::conversation::goal;
use crate::gui::Gui;
use crate::gui::main::events::with_session;
use crate::gui::ui::{AppWindow, Goals};
use am_chat::goal::Goal;
use am_core::locale::tr;

pub fn show(window: &AppWindow, found: Option<&Goal>) {
    let goals = window.global::<Goals<'_>>();
    goals.set_condition(found.map_or("", |one| one.condition.as_str()).into());
    goals.set_progress(found.map_or_default(goal::progress).into());
    goals.set_met(found.is_some_and(|one| one.met));
}

/// 這次送出要加上的完成條件
pub fn wanted(gui: &Gui) -> Option<String> {
    let window = gui.window.upgrade()?;
    let goals = window.global::<Goals<'_>>();
    let draft = goals.get_draft();
    (goals.get_adding() && gui.enabled("goal") && !draft.trim().is_empty()).then(|| draft.to_string())
}

/// 送出了、換了 session，或 plugin 移除：打到一半的條件不留
pub fn reset(window: &AppWindow) {
    let goals = window.global::<Goals<'_>>();
    goals.set_adding(false);
    goals.set_draft(SharedString::new());
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let target = Rc::clone(gui);
    window.global::<Goals<'_>>().on_clear(move || {
        with_session(&target, tr("Dropping the goal…"), goal::clear, |_, ()| ());
    });
}
