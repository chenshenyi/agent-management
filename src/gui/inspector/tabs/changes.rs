//! Git 分頁。

use std::collections::BTreeSet;
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::files::status_code;
use super::history;
use crate::actions::Context;
use crate::actions::inspect::{self, Overview, Target};
use crate::gui::Gui;
use crate::gui::inspector::{Load, finished_reading, load, refresh, selection, started_reading, viewer, with_window};
use crate::gui::main::view::{list, sync};
use crate::gui::ui::{AppWindow, ChangeRow, Inspector};
use crate::model::session::Mode;
use am_core::problem::Problem;
use am_explorer::git::staging::{self, Area, Row};

fn number(depth: usize) -> i32 {
    i32::try_from(depth).unwrap_or(i32::MAX)
}

fn row(one: &Row) -> ChangeRow {
    match one {
        Row::Header { area, count, open } => {
            let heading = match area {
                Area::Conflicts => "衝突",
                Area::Staged => "已暫存",
                Area::Unstaged => "改動",
            };
            ChangeRow {
                header: true,
                staged: *area == Area::Staged,
                key: area.key().into(),
                open: *open,
                label: format!("{heading}（{count}）").into(),
                ..ChangeRow::default()
            }
        }
        Row::Folder { area, key, path, name, depth, open } => ChangeRow {
            folder: true,
            staged: *area == Area::Staged,
            key: key.as_str().into(),
            open: *open,
            label: name.as_str().into(),
            path: path.as_str().into(),
            depth: number(*depth),
            ..ChangeRow::default()
        },
        Row::File { area, path, name, depth, status } => ChangeRow {
            staged: *area == Area::Staged,
            label: name.as_str().into(),
            path: path.as_str().into(),
            depth: number(*depth),
            letter: status.letter().into(),
            status: status_code(Some(*status)),
            ..ChangeRow::default()
        },
    }
}

/// 用最後一次讀到的改動重畫清單（收合狀態改了不必重讀）
pub fn show_rows(gui: &Gui) {
    with_window(gui, |_, inspector| {
        let mut closed: BTreeSet<String> = [
            (Area::Conflicts, inspector.get_conflicts_open()),
            (Area::Staged, inspector.get_staged_open()),
            (Area::Unstaged, inspector.get_unstaged_open()),
        ]
        .into_iter()
        .filter(|&(_, open)| !open)
        .map(|(area, _)| area.key().to_owned())
        .collect();
        let as_tree = inspector.get_tree_changes();
        let state = gui.inspector.borrow();
        closed.extend(state.closed_folders.iter().cloned());
        let rows: Vec<ChangeRow> = staging::rows(&state.changes, as_tree, &closed).iter().map(row).collect();
        drop(state);
        let current = inspector.get_changes();
        if current.row_count() != rows.len() || current.iter().zip(&rows).any(|(old, new)| old != *new) {
            sync(&inspector.get_changes(), rows, PartialEq::eq, |new| inspector.set_changes(new));
        }
    });
    selection::paint(gui);
}

fn toggle(gui: &Gui, key: &str) {
    with_window(gui, |_, inspector| {
        match key {
            "conflicts" => inspector.set_conflicts_open(!inspector.get_conflicts_open()),
            "staged" => inspector.set_staged_open(!inspector.get_staged_open()),
            "unstaged" => inspector.set_unstaged_open(!inspector.get_unstaged_open()),
            folder => {
                let mut state = gui.inspector.borrow_mut();
                if !state.closed_folders.remove(folder) {
                    state.closed_folders.insert(folder.to_owned());
                }
                // 資料夾列的鍵是 `區段:路徑`；點它也算選到
                if let Some((area, path)) = folder.split_once(':') {
                    path.clone_into(&mut state.selected.change);
                    state.selected.staged = area == Area::Staged.key();
                }
            }
        }
        inspector.invoke_layout_changed();
    });
}

pub fn clear(gui: &Gui) {
    gui.inspector.borrow_mut().changes.clear();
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
    gui.inspector.borrow_mut().changes.clone_from(&overview.changes);
    show_rows(gui);
    with_window(gui, |_, inspector| {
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
    let toggling = Rc::clone(gui);
    inspector.on_toggle_change(move |key| toggle(&toggling, &key));
    let remote = Rc::clone(gui);
    inspector.on_open_remote(move || {
        let Some(target) = remote.inspector.borrow().target.clone() else {
            return;
        };
        remote.spawn(
            "開啟 remote…",
            move |_| inspect::remote(&target).and_then(|url| inspect::open_url(&url)),
            |done, outcome| {
                if let Err(problem) = outcome {
                    done.say(&problem.to_string());
                }
            },
        );
    });
    let opening = Rc::clone(gui);
    inspector.on_open_change(move |path, staged| {
        selection::select(&opening, |selected| {
            path.as_str().clone_into(&mut selected.change);
            selected.staged = staged;
        });
        viewer::open(&opening, viewer::Source::Diff { path: path.into(), staged }, 0);
    });
}
