//! Git 分頁下半的 commit 歷史，以及用 AI 寫 commit message。

use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _};

use super::super::Gui;
use super::super::main::view::list;
use super::super::ui::{AppWindow, CommitRow, Inspector};
use super::{Load, load, refresh, selection, viewer, with_window};
use crate::actions::inspect;
use crate::model::inspect::history::Commit;

/// 一次多列幾筆
pub const PAGE: usize = 200;

fn row(commit: &Commit) -> CommitRow {
    CommitRow {
        hash: commit.hash.as_str().into(),
        subject: commit.subject.as_str().into(),
        meta: format!("{} · {} · {}", commit.short, commit.author, commit.when).into(),
        refs: commit.refs.as_str().into(),
        selected: false,
    }
}

/// `limit` 是這次要求的筆數；拿滿了代表可能還有
pub fn show(gui: &Gui, commits: &[Commit], limit: usize) {
    with_window(gui, |_, inspector| {
        let rows: Vec<CommitRow> = commits.iter().map(row).collect();
        // 內容沒變就不換清單，捲動位置才不會跳掉
        let current = inspector.get_history();
        if current.row_count() != rows.len() || current.iter().zip(&rows).any(|(old, new)| old != *new) {
            inspector.set_history(list(rows));
        }
        inspector.set_history_more(commits.len() >= limit);
    });
    selection::paint(gui);
}

pub fn clear(gui: &Gui) {
    show(gui, &[], 1);
    with_window(gui, |_, inspector| inspector.set_generating(false));
}

/// 產生的訊息取代訊息框裡的內容
fn generate(gui: &Gui) {
    let Some(target) = gui.inspector.borrow().target.clone() else {
        return;
    };
    let context = gui.context.borrow().clone();
    with_window(gui, |_, inspector| {
        inspector.set_generating(true);
        inspector.set_git_message("".into());
    });
    load(
        gui,
        Load::Message,
        move || inspect::message(&context, &target),
        |done, outcome| {
            with_window(done, |_, inspector| {
                inspector.set_generating(false);
                match outcome {
                    Ok(message) => inspector.set_commit_message(message.into()),
                    Err(problem) => inspector.set_git_message(problem.to_string().into()),
                }
            });
        },
    );
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    let generating = Rc::clone(gui);
    inspector.on_generate(move || generate(&generating));
    let opening = Rc::clone(gui);
    inspector.on_open_commit(move |hash| {
        selection::select(&opening, |selected| hash.as_str().clone_into(&mut selected.commit));
        viewer::open(&opening, viewer::Source::Commit(hash.into()), 0);
    });
    let paging = Rc::clone(gui);
    inspector.on_load_more(move || {
        {
            let mut state = paging.inspector.borrow_mut();
            state.history_limit = state.history_limit.saturating_add(PAGE);
        }
        refresh(&paging);
    });
}
