//! 分支的對話框：標題，與要不要在新的 worktree 做。

use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::super::{check, close, open};
use crate::actions::Context;
use crate::actions::conversation::branch;
use crate::gui::main::events::{selected_session, session_key};
use crate::gui::ui::{AppWindow, Branching, DialogKind};
use crate::gui::{Gui, inspector};
use crate::model::session::Session;
use am_core::locale::tr;

/// 選到的 session
pub fn show(gui: &Gui, window: &AppWindow) {
    let Some(session) = selected_session(gui) else {
        return;
    };
    let shown = window.global::<Branching<'_>>();
    shown.set_title(branch::title(&session).into());
    shown.set_repository(inspector::in_repository(gui));
    shown.set_worktree(false);
    shown.set_branch(SharedString::new());
    shown.set_carry(false);
    shown.set_changed(-1);
    open(window, DialogKind::Branch);
    if shown.get_repository() {
        count(gui, session);
    }
}

/// 有幾個檔案沒 commit；讀不出來（例：有衝突）當作沒有東西可帶，原因寫在對話框
fn count(gui: &Gui, session: Session) {
    let id = session.id.clone();
    let work = move |context: &Context| branch::uncommitted(context, &session).map(|one| one.files);
    gui.background(work, move |done, outcome| {
        // 讀完之前換了別的 session：那一次開的對話框會自己讀
        let current = selected_session(done).is_some_and(|one| one.id == id);
        let Some(shown) = done.window.upgrade().filter(|_| current) else {
            return;
        };
        let files = check(&shown, outcome).map_or(0, |files| i32::try_from(files).unwrap_or(i32::MAX));
        shown.global::<Branching<'_>>().set_changed(files);
    });
}

fn create(gui: &Gui, window: &AppWindow) {
    let Some(session) = selected_session(gui) else {
        return;
    };
    let form = window.global::<Branching<'_>>();
    let title = form.get_title().to_string();
    let wanted = (form.get_repository() && form.get_worktree()).then(|| form.get_branch().to_string());
    let carry = wanted.is_some() && form.get_carry() && form.get_changed() > 0;
    let work = move |context: &Context| branch::create(context, &session, &title, wanted.as_deref(), carry);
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
