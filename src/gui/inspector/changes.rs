//! Git 分頁。

use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::super::Gui;
use super::super::main::view::list;
use super::super::ui::{AppWindow, ChangeRow, Inspector};
use super::files::status_code;
use super::history;
use super::{Load, finished_reading, load, refresh, started_reading, viewer, with_window};
use crate::actions::Context;
use crate::actions::inspect::{self, Overview, Target};
use crate::model::inspect::changes::{Change, Status};
use crate::model::session::Mode;
use crate::system::problem::Problem;

const CONFLICTS: &str = "衝突";
const STAGED: &str = "已暫存";
const UNSTAGED: &str = "改動";

/// 一個區段：標題、是不是已暫存、裡面的改動
type Section<'change> = (&'static str, bool, Vec<(&'change Change, Status)>);

/// 分區：衝突、已暫存、改動（含未追蹤）。區段標頭的路徑是空的，按鈕作用在整區
fn rows(changes: &[Change]) -> Vec<ChangeRow> {
    let sections: [Section<'_>; 3] = [
        (CONFLICTS, false, changes.iter().filter(|one| one.conflicted()).map(|one| (one, Status::Conflict)).collect()),
        (STAGED, true, changes.iter().filter_map(|one| Some((one, one.staged?))).collect()),
        (
            UNSTAGED,
            false,
            changes.iter().filter(|one| !one.conflicted()).filter_map(|one| Some((one, one.unstaged?))).collect(),
        ),
    ];
    let mut rows = Vec::new();
    for (heading, staged, found) in sections.into_iter().filter(|(_, _, found)| !found.is_empty()) {
        let label = format!("{heading}（{}）", found.len()).into();
        rows.push(ChangeRow { header: true, staged, label, ..ChangeRow::default() });
        rows.extend(found.into_iter().map(|(change, status)| ChangeRow {
            header: false,
            staged,
            label: change.path.as_str().into(),
            path: change.path.as_str().into(),
            letter: status.letter().into(),
            status: status_code(Some(status)),
        }));
    }
    rows
}

pub fn clear(gui: &Gui) {
    with_window(gui, |_, inspector| {
        inspector.set_changes(list(Vec::new()));
        inspector.set_has_staged(false);
        inspector.set_branch(SharedString::new());
        inspector.set_git_message(SharedString::new());
        inspector.set_git_warning(SharedString::new());
        inspector.set_commit_message(SharedString::new());
    });
}

/// 這個 repo 裡有沒有 agent 正在背景執行
pub fn running(context: &Context, target: &Target) -> bool {
    let Some(top) = &target.top else {
        return false;
    };
    let sessions = context.store.list().unwrap_or_default();
    sessions
        .iter()
        .filter(|one| one.directory.starts_with(top))
        .any(|one| context.store.holder(&one.id).ok().flatten().is_some_and(|holder| holder.mode == Mode::Headless))
}

fn show(gui: &Gui, overview: &Overview, busy: bool) {
    with_window(gui, |_, inspector| {
        let rows = rows(&overview.changes);
        let current = inspector.get_changes();
        if current.row_count() != rows.len() || current.iter().zip(&rows).any(|(old, new)| old != *new) {
            inspector.set_changes(list(rows));
        }
        inspector.set_has_staged(overview.changes.iter().any(|one| one.staged.is_some()));
        inspector.set_branch(overview.branch.as_str().into());
        let warning = if busy { "有 agent 正在這個 repo 執行，commit 前先確認它做完了" } else { "" };
        inspector.set_git_warning(warning.into());
    });
}

pub fn load_status(gui: &Gui) {
    let Some(target) = gui.inspector.borrow().target.clone() else {
        return;
    };
    if target.top.is_none() {
        return;
    }
    let context = gui.context.borrow().clone();
    let limit = gui.inspector.borrow().history_limit;
    started_reading(gui);
    load(
        gui,
        Load::Git,
        move || {
            let overview = inspect::status(&target)?;
            let commits = inspect::log(&target, limit)?;
            Ok::<_, Problem>((overview, commits, running(&context, &target)))
        },
        move |done, outcome| {
            finished_reading(done);
            match outcome {
                Ok((overview, commits, busy)) => {
                    show(done, &overview, busy);
                    history::show(done, &commits, limit);
                }
                Err(problem) => with_window(done, |_, one| one.set_git_message(problem.to_string().into())),
            }
        },
    );
}

/// 改 index 或 commit：走跟其他寫入一樣的背景工作
fn change(gui: &Gui, label: &str, work: impl FnOnce(&Target) -> Result<(), String> + Send + 'static, committed: bool) {
    let Some(target) = gui.inspector.borrow().target.clone() else {
        return;
    };
    gui.spawn(
        label,
        move |_| work(&target),
        move |done, outcome| {
            with_window(done, |_, inspector| {
                if committed && outcome.is_ok() {
                    inspector.set_commit_message(SharedString::new());
                }
                inspector.set_git_message(outcome.err().unwrap_or_default().into());
            });
            refresh(done);
            viewer::reload(done);
        },
    );
}

/// 空字串代表整區
fn paths(path: &str) -> Vec<String> {
    if path.is_empty() { Vec::new() } else { vec![path.to_owned()] }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    let staging = Rc::clone(gui);
    inspector.on_stage(move |path| {
        let paths = paths(&path);
        let work = move |one: &Target| inspect::stage(one, &paths).map_err(|problem| problem.to_string());
        change(&staging, "暫存中…", work, false);
    });
    let unstaging = Rc::clone(gui);
    inspector.on_unstage(move |path| {
        let paths = paths(&path);
        let work = move |one: &Target| inspect::unstage(one, &paths).map_err(|problem| problem.to_string());
        change(&unstaging, "取消暫存中…", work, false);
    });
    let committing = Rc::clone(gui);
    inspector.on_commit(move || {
        let mut message = String::new();
        with_window(&committing, |_, one| message = one.get_commit_message().into());
        let work = move |one: &Target| inspect::commit(one, &message).map(drop).map_err(|problem| problem.to_string());
        change(&committing, "commit 中…", work, true);
    });
    let opening = Rc::clone(gui);
    inspector.on_open_change(move |path, staged| {
        viewer::open(&opening, viewer::Source::Diff { path: path.into(), staged }, 0);
    });
}
