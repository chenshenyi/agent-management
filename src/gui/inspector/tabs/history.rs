//! Git 分頁下半的 commit 歷史，以及用 AI 寫 commit message。

use std::collections::BTreeMap;
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _};

use super::files::status_code;
use crate::actions::inspect;
use crate::gui::Gui;
use crate::gui::inspector::{Load, load, refresh, selection, viewer, with_window};
use crate::gui::main::view::sync;
use crate::gui::ui::{AppWindow, CommitRow, Inspector};
use crate::model::inspect::find::files::{self, Entry};
use crate::model::inspect::git::changes::Status;
use crate::model::inspect::git::history::{Commit, FileChange, compact};

/// 一次多列幾筆
pub const PAGE: usize = 200;

pub(super) fn row(commit: &Commit, open: bool) -> CommitRow {
    CommitRow {
        hash: commit.hash.as_str().into(),
        subject: commit.subject.as_str().into(),
        message: commit.message.as_str().into(),
        meta: [commit.short.as_str(), commit.author.as_str(), commit.when.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
            .into(),
        refs: commit.refs.as_str().into(),
        open,
        ..CommitRow::default()
    }
}

/// 展開的 commit 底下動到的檔案：平行列出完整路徑，或照資料夾排成樹
pub(super) fn file_rows(hash: &str, changes: &[FileChange], as_tree: bool) -> Vec<CommitRow> {
    let statuses: BTreeMap<String, Status> = changes.iter().map(|one| (one.path.clone(), one.status)).collect();
    let entries = if as_tree {
        compact(files::from_paths(changes.iter().map(|one| one.path.as_str()), &statuses))
    } else {
        changes
            .iter()
            .map(|one| Entry {
                path: one.path.clone(),
                name: one.path.clone(),
                depth: 0,
                directory: false,
                expanded: false,
                status: Some(one.status),
            })
            .collect()
    };
    entries
        .into_iter()
        .map(|entry| CommitRow {
            hash: hash.into(),
            kind: if entry.directory { 1 } else { 2 },
            path: entry.path.as_str().into(),
            name: entry.name.as_str().into(),
            depth: i32::try_from(entry.depth).unwrap_or_default(),
            status: status_code(entry.status),
            letter: entry.status.filter(|_| !entry.directory).map_or("", Status::letter).into(),
            ..CommitRow::default()
        })
        .collect()
}

/// 用快取的 commit 與展開的那一個重畫清單
pub fn redraw(gui: &Gui) {
    with_window(gui, |_, inspector| {
        let state = gui.inspector.borrow();
        let mut rows: Vec<CommitRow> = Vec::with_capacity(state.commits.len());
        for commit in &state.commits {
            let open = state.open_commit.as_deref() == Some(commit.hash.as_str());
            rows.push(row(commit, open));
            if open {
                rows.extend(file_rows(&commit.hash, &state.commit_files, inspector.get_tree_changes()));
            }
        }
        // 內容沒變就不換清單，捲動位置才不會跳掉
        let current = inspector.get_history();
        if current.row_count() != rows.len() || current.iter().zip(&rows).any(|(old, new)| old != *new) {
            sync(&inspector.get_history(), rows, PartialEq::eq, |new| inspector.set_history(new));
        }
    });
    super::snapshots::redraw(gui);
    selection::paint(gui);
}

/// `limit` 是這次要求的筆數；拿滿了代表可能還有
pub fn show(gui: &Gui, commits: &[Commit], limit: usize) {
    gui.inspector.borrow_mut().commits = commits.to_vec();
    redraw(gui);
    with_window(gui, |_, inspector| inspector.set_history_more(commits.len() >= limit));
}

/// 點 commit：展開或收合它動到的檔案，同時在中間欄看整個 commit
fn open(gui: &Gui, hash: &str) {
    if hash.is_empty() {
        return;
    }
    selection::select(gui, |selected| {
        hash.clone_into(&mut selected.commit);
        selected.commit_file.clear();
    });
    let opening = {
        let mut state = gui.inspector.borrow_mut();
        if state.open_commit.as_deref() == Some(hash) {
            state.open_commit = None;
        } else {
            state.open_commit = Some(hash.to_owned());
        }
        state.commit_files.clear();
        state.open_commit.clone()
    };
    redraw(gui);
    viewer::open(gui, viewer::Source::Commit(hash.to_owned()), 0);
    let (Some(wanted), Some(target)) = (opening, gui.inspector.borrow().target.clone()) else {
        return;
    };
    let asked = wanted.clone();
    load(
        gui,
        Load::CommitFiles,
        move || inspect::commit_files(&target, &asked),
        move |done, outcome| {
            // 等的時候換成展開別的 commit，這份就不要了
            if done.inspector.borrow().open_commit.as_deref() != Some(wanted.as_str()) {
                return;
            }
            done.inspector.borrow_mut().commit_files = outcome.unwrap_or_default();
            redraw(done);
        },
    );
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
    inspector.on_open_commit(move |hash| open(&opening, &hash));
    let file_opening = Rc::clone(gui);
    inspector.on_open_commit_file(move |hash, path| {
        selection::select(&file_opening, |selected| {
            hash.as_str().clone_into(&mut selected.commit);
            path.as_str().clone_into(&mut selected.commit_file);
        });
        viewer::open(&file_opening, viewer::Source::CommitFile { hash: hash.into(), path: path.into() }, 0);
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
