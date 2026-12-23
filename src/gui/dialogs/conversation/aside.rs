//! 旁問的小視窗：問題送出後在背景等答案，期間還能做別的。

use std::rc::Rc;
use std::thread;

use slint::{ComponentHandle as _, ModelRc, SharedString};

use super::super::open;
use crate::actions::conversation::aside::ask;
use crate::gui::Gui;
use crate::gui::main::conversation::reply;
use crate::gui::main::events::selected_session;
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, Aside, DialogKind, Dialogs};
use am_core::problem::Outcome;

fn clear(aside: &Aside<'_>) {
    aside.set_asked(SharedString::new());
    aside.set_answer(SharedString::new());
    aside.set_blocks(ModelRc::default());
}

/// 同一個 session 的留著：關掉再打開還看得到剛才的答案
fn show(gui: &Gui) {
    let (Some(window), Some(session)) = (gui.window.upgrade(), selected_session(gui)) else {
        return;
    };
    let aside = window.global::<Aside<'_>>();
    if aside.get_session() != session.id.as_str() {
        aside.set_session(session.id.into());
        aside.set_asking(false);
        aside.set_question(SharedString::new());
        clear(&aside);
    }
    open(&window, DialogKind::Aside);
}

fn start(gui: &Gui, question: &str) {
    let (Some(window), Some(session)) = (gui.window.upgrade(), selected_session(gui)) else {
        return;
    };
    let aside = window.global::<Aside<'_>>();
    if aside.get_asking() || question.trim().is_empty() {
        return;
    }
    clear(&aside);
    aside.set_asked(question.trim().into());
    aside.set_asking(true);
    window.global::<Dialogs<'_>>().set_message(SharedString::new());
    let context = gui.context.borrow().clone();
    let (question, sender) = (question.to_owned(), gui.jobs.0.clone());
    // 不佔用「一次做一件」的那個位置：只是問，期間還能做別的
    drop(thread::spawn(move || {
        let found = ask(&context, &session, &question);
        drop(sender.send(Box::new(move |done: &Gui| arrived(done, &session.id, found))));
    }));
}

/// 答案來了；期間改問別的 session 就不用了
fn arrived(gui: &Gui, id: &str, found: Outcome<String>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let aside = window.global::<Aside<'_>>();
    if aside.get_session() != id {
        return;
    }
    aside.set_asking(false);
    let shown = window.global::<Dialogs<'_>>().get_kind() == DialogKind::Aside;
    match found {
        Ok(answer) => {
            aside.set_blocks(list(reply::blocks(&answer, &gui.languages.current(&gui.context.borrow(), &window))));
            aside.set_answer(answer.into());
            aside.set_question(SharedString::new());
        }
        // 對話框已經關掉的話，原因寫在主畫面下方
        Err(problem) if shown => window.global::<Dialogs<'_>>().set_message(problem.to_string().into()),
        Err(problem) => gui.say(&problem.to_string()),
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let aside = window.global::<Aside<'_>>();
    let opened = Rc::clone(gui);
    aside.on_open(move || show(&opened));
    let asked = Rc::clone(gui);
    aside.on_ask(move |question| start(&asked, &question));
}
