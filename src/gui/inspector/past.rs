//! 資料夾頁的歷史對話：列出 Claude Code 在這個資料夾做過的，挑一段納入管理後接續。

use std::rc::Rc;

use slint::ComponentHandle as _;

use super::super::Gui;
use super::super::main::view::list;
use super::super::ui::{AppWindow, Inspector, PastRow};
use super::{Load, load, with_window};
use crate::actions::Context;
use crate::actions::session::past::{self, Entry};
use crate::model::session::Session;
use crate::model::session::State;
use crate::model::workspace::tree::Item;
use crate::system::problem::Outcome;

/// 歷史最多列幾段
const LIMIT: usize = 30;

fn row(entry: &Entry) -> PastRow {
    PastRow {
        id: entry.past.id.as_str().into(),
        title: entry.past.title.as_str().into(),
        when: entry.modified_label().into(),
        managed: entry.managed,
    }
}

pub fn clear(gui: &Gui) {
    with_window(gui, |_, inspector| inspector.set_past(list(Vec::new())));
}

/// 重讀目前資料夾的歷史（背景）
pub fn reload(gui: &Gui) {
    let Some(target) = gui.inspector.borrow().target.clone() else {
        return clear(gui);
    };
    let context = gui.context.borrow().clone();
    load(
        gui,
        Load::Past,
        move || past::history(&context, &target.directory, LIMIT),
        |done, outcome: Outcome<Vec<Entry>>| {
            let rows = outcome.unwrap_or_default().iter().map(row).collect();
            with_window(done, |_, inspector| inspector.set_past(list(rows)));
        },
    );
}

fn resume(gui: &Gui, id: &str) {
    let Some(target) = gui.inspector.borrow().target.clone() else {
        return;
    };
    let id = id.to_owned();
    let work = move |context: &Context| -> Outcome<Session> { past::adopt(context, &target.directory, &id, None) };
    gui.spawn("接續中…", work, |done, outcome| {
        let adopted = outcome.map_err(|problem| done.say(&problem.to_string())).ok();
        if let Some(session) = adopted {
            done.select(&Item::Session { id: session.id, state: State::Idle }.key());
            done.rescan();
        }
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let resuming = Rc::clone(gui);
    window.global::<Inspector<'_>>().on_resume_past(move |id| resume(&resuming, &id));
}
