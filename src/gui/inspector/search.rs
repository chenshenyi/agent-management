//! 搜尋分頁：一次只跑一個搜尋，找到的分批放上畫面。

use std::mem;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use slint::{ComponentHandle as _, Model as _, SharedString, VecModel};

use super::super::Gui;
use super::super::main::view::list;
use super::super::ui::{AppWindow, HitRow, Inspector};
use super::{Load, layout_changed, next, viewer, with_window};
use crate::model::inspect::search::{self, FileMatches, Query};

/// 累積多久送一批給畫面
const BATCH: Duration = Duration::from_millis(150);

pub fn clear(gui: &Gui) {
    with_window(gui, |_, inspector| {
        inspector.set_hits(list(Vec::new()));
        inspector.set_search_status("".into());
    });
}

fn patterns(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|one| !one.is_empty()).map(str::to_owned).collect()
}

fn rows(files: Vec<FileMatches>) -> Vec<HitRow> {
    let mut rows = Vec::new();
    for file in files {
        let path: SharedString = file.path.into();
        rows.push(HitRow { header: true, path: path.clone(), ..HitRow::default() });
        rows.extend(file.matches.into_iter().map(|one| HitRow {
            header: false,
            path: path.clone(),
            line: i32::try_from(one.line).unwrap_or(i32::MAX),
            before: one.before.into(),
            found: one.found.into(),
            after: one.after.into(),
        }));
    }
    rows
}

fn append(gui: &Gui, files: Vec<FileMatches>) {
    with_window(gui, |_, inspector| {
        if let Some(model) = inspector.get_hits().as_any().downcast_ref::<VecModel<HitRow>>() {
            model.extend(rows(files));
        }
    });
}

fn run(gui: &Gui) {
    let Some(directory) = gui.inspector.borrow().target.as_ref().map(|target| target.directory.clone()) else {
        return;
    };
    let mut query = Query::default();
    with_window(gui, |_, inspector| {
        query = Query {
            pattern: inspector.get_query().into(),
            regex: inspector.get_regex(),
            case_sensitive: inspector.get_case_sensitive(),
            include: patterns(&inspector.get_include()),
            exclude: patterns(&inspector.get_exclude()),
        };
    });
    layout_changed(gui);
    clear(gui);
    let cancel = Arc::new(AtomicBool::new(false));
    gui.inspector.borrow_mut().cancel.store(true, Ordering::Relaxed);
    gui.inspector.borrow_mut().cancel = Arc::clone(&cancel);
    let (generation, sender) = next(gui, Load::Search);
    if query.pattern.is_empty() {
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
        let outcome = search::search(&directory, &query, &cancel, |file| {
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

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    let target = Rc::clone(gui);
    inspector.on_run_search(move || run(&target));
    let opening = Rc::clone(gui);
    inspector.on_open_hit(move |path, line| {
        let file = opening.inspector.borrow().target.as_ref().map(|one| one.directory.join(path.as_str()));
        if let Some(file) = file {
            viewer::open(&opening, viewer::Source::File(file), line);
        }
    });
}
