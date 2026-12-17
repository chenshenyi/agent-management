//! 重新命名 session。

use std::rc::Rc;

use slint::ComponentHandle as _;

use super::super::Gui;
use super::super::main::events::selected_session;
use super::super::ui::{AppWindow, DialogKind, Dialogs};
use super::{check, close, open};
use crate::actions::Context;
use crate::actions::session;
use crate::system::problem::Problem;

/// 目前選到的 session 開改名對話框
pub fn open_for_selected(gui: &Gui, window: &AppWindow) {
    let found = selected_session(gui);
    let Some(found) = found else {
        return gui.say("先選一個 session");
    };
    let dialogs = window.global::<Dialogs<'_>>();
    dialogs.set_rename_heading("重新命名 session".into());
    dialogs.set_rename_text(found.title.as_str().into());
    gui.dialog.borrow_mut().renaming = Some(found.id);
    open(window, DialogKind::Rename);
}

fn confirm(gui: &Gui, window: &AppWindow) {
    let Some(id) = gui.dialog.borrow().renaming.clone() else {
        return;
    };
    let title = window.global::<Dialogs<'_>>().get_rename_text().to_string();
    let work = move |context: &Context| {
        let found = context.store.get(&id)?.ok_or_else(|| Problem::Refused("這個 session 已經不在了".to_owned()))?;
        session::rename(context, &found, &title)
    };
    gui.spawn("儲存中…", work, |done, outcome| {
        let Some(shown) = done.window.upgrade() else {
            return;
        };
        if check(&shown, outcome).is_some() {
            close(&shown);
            done.refresh();
        }
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let target = Rc::clone(gui);
    window.global::<Dialogs<'_>>().on_confirm_rename(move || {
        if let Some(shown) = target.window.upgrade() {
            confirm(&target, &shown);
        }
    });
}
