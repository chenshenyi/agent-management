//! 分支的對話框：標題，與要不要在新的 worktree 做。

use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::super::{check, close, open};
use crate::actions::Context;
use crate::actions::conversation::branch;
use crate::gui::Gui;
use crate::gui::main::events::{selected_session, session_key};
use crate::gui::ui::{AppWindow, Branching, DialogKind};
use am_core::locale::tr;

/// 選到的 session
pub fn show(gui: &Gui, window: &AppWindow) {
    let Some(session) = selected_session(gui) else {
        return;
    };
    let shown = window.global::<Branching<'_>>();
    shown.set_title(branch::title(&session).into());
    shown.set_repository(am_git::toplevel(&session.directory).is_some());
    shown.set_worktree(false);
    shown.set_branch(SharedString::new());
    open(window, DialogKind::Branch);
}

fn create(gui: &Gui, window: &AppWindow) {
    let Some(session) = selected_session(gui) else {
        return;
    };
    let form = window.global::<Branching<'_>>();
    let title = form.get_title().to_string();
    let wanted = (form.get_repository() && form.get_worktree()).then(|| form.get_branch().to_string());
    let work = move |context: &Context| branch::create(context, &session, &title, wanted.as_deref());
    gui.spawn(tr("Copying the conversation…"), work, move |done, outcome| {
        let Some(shown) = done.window.upgrade() else {
            return;
        };
        // 沒複製成時 worktree 可能已經開好了
        done.rescan();
        if let Some(made) = check(&shown, outcome) {
            close(&shown);
            done.select(&session_key(&made.session.id));
            done.say(&made.notes.join("\n"));
        }
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let target = Rc::clone(gui);
    window.global::<Branching<'_>>().on_create(move || {
        if let Some(shown) = target.window.upgrade() {
            create(&target, &shown);
        }
    });
}
