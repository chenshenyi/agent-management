//! 搜尋分頁：一次只跑一個搜尋，找到的分批放上畫面；平行或樹狀顯示；取代前先預覽。

use std::collections::BTreeSet;
use std::mem;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use slint::{ComponentHandle as _, SharedString};

use super::changes;
use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::gui::Gui;
use crate::gui::inspector::{Load, layout_changed, next, selection, viewer, with_window};
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, DialogKind, Dialogs, HitRow, Inspector};
use crate::model::inspect::find::replace::Replacement;
use crate::model::inspect::find::results::{self, Row};
use crate::model::inspect::find::search::{self, FileMatches, Query};
use crate::system::problem::Outcome;

/// 累積多久送一批給畫面
const BATCH: Duration = Duration::from_millis(150);
const KIND_FOLDER: i32 = 0;
const KIND_FILE: i32 = 1;
const KIND_MATCH: i32 = 2;
/// 預覽最多列幾個檔案
const LISTED: usize = 30;

/// 目前的搜尋結果
#[derive(Debug, Default)]
pub struct Found {
    files: Vec<FileMatches>,
    collapsed: BTreeSet<String>,
    /// 等確認的取代：查詢、只改哪個檔案、預覽的總數
    pending: Option<(Query, Option<String>, usize)>,
}

fn number(value: usize) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

fn row(row: Row<'_>) -> HitRow {
    match row {
        Row::Folder { path, name, depth, open } => HitRow {
            kind: KIND_FOLDER,
            path: path.into(),
            name: name.into(),
            depth: number(depth),
            open,
            ..HitRow::default()
        },
        Row::File { path, name, depth, open, count } => HitRow {
            kind: KIND_FILE,
            path: path.into(),
            name: name.into(),
            depth: number(depth),
            open,
            count: number(count),
            ..HitRow::default()
        },
        Row::Match { path, depth, found } => HitRow {
            kind: KIND_MATCH,
            path: path.into(),
            depth: number(depth),
            line: number(found.line),
            before: found.before.as_str().into(),
            found: found.found.as_str().into(),
            replaced: found.replaced.as_deref().unwrap_or_default().into(),
            after: found.after.as_str().into(),
            ..HitRow::default()
        },
    }
}

/// 照目前的顯示方式重畫結果
pub fn show(gui: &Gui) {
    with_window(gui, |_, inspector| {
        let state = gui.inspector.borrow();
        let found = &state.found;
        let folders = if inspector.get_tree_results() { results::folders(&found.files) } else { Vec::new() };
        let rows = results::rows(&found.files, &folders, &found.collapsed).into_iter().map(row).collect();
        inspector.set_hits(list(rows));
    });
    selection::paint(gui);
}

pub fn clear(gui: &Gui) {
    gui.inspector.borrow_mut().found = Found::default();
    with_window(gui, |_, inspector| {
        inspector.set_hits(list(Vec::new()));
        inspector.set_search_status("".into());
    });
}

fn patterns(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|one| !one.is_empty()).map(str::to_owned).collect()
}

fn query(inspector: &Inspector<'_>) -> Query {
    Query {
        pattern: inspector.get_query().into(),
        regex: inspector.get_regex(),
        case_sensitive: inspector.get_case_sensitive(),
        include: patterns(&inspector.get_include()),
        exclude: patterns(&inspector.get_exclude()),
        replacement: inspector.get_replacing().then(|| inspector.get_replacement().into()),
    }
}

fn append(gui: &Gui, files: Vec<FileMatches>) {
    gui.inspector.borrow_mut().found.files.extend(files);
    show(gui);
}

pub fn run(gui: &Gui) {
    let Some(directory) = gui.inspector.borrow().target.as_ref().map(|target| target.directory.clone()) else {
        return;
    };
    let mut wanted = Query::default();
    with_window(gui, |_, inspector| wanted = query(inspector));
    layout_changed(gui);
    clear(gui);
    let cancel = Arc::new(AtomicBool::new(false));
    gui.inspector.borrow_mut().cancel.store(true, Ordering::Relaxed);
    gui.inspector.borrow_mut().cancel = Arc::clone(&cancel);
    let (generation, sender) = next(gui, Load::Search);
    if wanted.pattern.is_empty() {
        return;
    }
    with_window(gui, |_, inspector| inspector.set_search_status("搜尋中…".into()));
    drop(thread::spawn(move || {
        let mut batch = Vec::new();
        let mut sent = Instant::now();
        let deliver = |files: Vec<FileMatches>| {
            let apply = move |done: &Gui| append(done, files);
            // 接收端關閉代表視窗已經關了
            drop(sender.send((Load::Search, generation, Box::new(apply))));
        };
        let outcome = search::search(&directory, &wanted, &cancel, |file| {
            batch.push(file);
            if sent.elapsed() >= BATCH {
                deliver(mem::take(&mut batch));
                sent = Instant::now();
            }
        });
        deliver(batch);
        let status = match outcome {
            Ok(summary) if summary.matches == 0 => "沒有符合的".to_owned(),
            Ok(summary) => {
                let more = if summary.truncated { "（太多，只列前面的）" } else { "" };
                format!("{} 個檔案、{} 處{more}", summary.files, summary.matches)
            }
            Err(reason) => reason,
        };
        let apply = move |done: &Gui| with_window(done, |_, inspector| inspector.set_search_status(status.into()));
        drop(sender.send((Load::Search, generation, Box::new(apply))));
    }));
}

fn describe(done: &Replacement, with: &str) -> String {
    let mut lines = vec![format!("{} 個檔案、{} 處會換成「{with}」", done.files.len(), done.total())];
    lines.extend(done.files.iter().take(LISTED).map(|file| format!("  {}  {} 處", file.path, file.count)));
    if done.files.len() > LISTED {
        lines.push(format!("  …共 {} 個檔案", done.files.len()));
    }
    lines.extend(done.skipped.iter().map(|path| format!("略過（不是 UTF-8）：{path}")));
    lines.join("\n")
}

/// 先算會改哪些，再開確認對話框。`only` 空的代表全部
fn preview(gui: &Gui, only: &str) {
    let Some(target) = gui.inspector.borrow().target.clone() else {
        return;
    };
    let mut wanted = Query::default();
    with_window(gui, |_, inspector| wanted = query(inspector));
    let only = (!only.is_empty()).then(|| only.to_owned());
    let kept = (wanted.clone(), only.clone());
    let work = move |context: &Context| {
        let found = inspect::replace(&target, &wanted, only.as_deref(), None, false)?;
        Ok((found, changes::running(context, &target)))
    };
    gui.spawn("檢查會改哪些檔案…", work, move |done, outcome: Outcome<(Replacement, bool)>| {
        let Some(window) = done.window.upgrade() else {
            return;
        };
        match outcome {
            Ok((found, _)) if found.total() == 0 => {
                with_window(done, |_, inspector| inspector.set_search_status("沒有符合的".into()));
            }
            Ok((found, busy)) => {
                let dialogs = window.global::<Dialogs<'_>>();
                let (planned, chosen) = kept;
                let mut text = describe(&found, planned.replacement.as_deref().unwrap_or_default());
                if busy {
                    text = format!("注意：有 agent 正在這個 repo 執行，可能同時在改這些檔案。\n\n{text}");
                }
                dialogs.set_replace_preview(text.into());
                dialogs.set_message(SharedString::new());
                done.inspector.borrow_mut().found.pending = Some((planned, chosen, found.total()));
                dialogs.set_kind(DialogKind::Replace);
            }
            Err(problem) => done.say(&problem.to_string()),
        }
    });
}

fn confirm(gui: &Gui) {
    let pending = gui.inspector.borrow().found.pending.clone();
    let target = gui.inspector.borrow().target.clone();
    let (Some((wanted, only, total)), Some(target)) = (pending, target) else {
        return;
    };
    let work = move |_: &Context| inspect::replace(&target, &wanted, only.as_deref(), Some(total), true).map(drop);
    gui.spawn("取代中…", work, |done, outcome| {
        let Some(window) = done.window.upgrade() else {
            return;
        };
        let dialogs = window.global::<Dialogs<'_>>();
        match outcome {
            Ok(()) => {
                dialogs.set_kind(DialogKind::None);
                run(done);
                viewer::reload(done);
            }
            Err(problem) => dialogs.set_message(problem.to_string().into()),
        }
    });
}

fn toggle(gui: &Gui, path: &str) {
    selection::select(gui, |selected| path.clone_into(&mut selected.hit));
    {
        let mut state = gui.inspector.borrow_mut();
        if !state.found.collapsed.remove(path) {
            state.found.collapsed.insert(path.to_owned());
        }
    }
    show(gui);
}

/// 搜尋結果跳到的檔案
fn open_hit(gui: &Gui, path: &str, line: i32) {
    selection::select(gui, |selected| path.clone_into(&mut selected.hit));
    let file = gui.inspector.borrow().target.as_ref().map(|one: &Target| one.directory.join(path));
    if let Some(file) = file {
        viewer::open(gui, viewer::Source::File(file), line);
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    let searching = Rc::clone(gui);
    inspector.on_run_search(move || run(&searching));
    let opening = Rc::clone(gui);
    inspector.on_open_hit(move |path, line| open_hit(&opening, &path, line));
    let toggling = Rc::clone(gui);
    inspector.on_toggle_result(move |path| toggle(&toggling, &path));
    let replacing = Rc::clone(gui);
    inspector.on_replace(move |only| preview(&replacing, &only));
    let confirming = Rc::clone(gui);
    window.global::<Dialogs<'_>>().on_confirm_replace(move || confirm(&confirming));
}
