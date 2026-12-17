//! 中間欄的檔案畫面：檔案內容或 diff。

use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::super::Gui;
use super::super::main::view::{list, short};
use super::super::ui::{AppWindow, Inspector, ViewRow};
use super::{Load, PAGE_VIEWER, load, with_window};
use crate::actions::inspect::{self, Target};
use crate::model::inspect::diff::{self, Kind, Line};
use crate::system::problem::{Outcome, Problem};

/// 比這大的檔案不在畫面上讀
const SIZE_LIMIT: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum Source {
    File(PathBuf),
    /// 路徑相對 repo 根目錄
    Diff {
        path: String,
        staged: bool,
    },
    Commit(String),
}

fn read(source: &Source, target: Option<&Target>) -> Outcome<Vec<Line>> {
    match source {
        Source::File(file) => {
            let size = fs::metadata(file).map_err(|error| Problem::io("讀取", file, &error))?.len();
            if size > SIZE_LIMIT {
                return Err(Problem::Refused("檔案太大，用 App 開啟".to_owned()));
            }
            let bytes = fs::read(file).map_err(|error| Problem::io("讀取", file, &error))?;
            Ok(diff::contents(&bytes))
        }
        Source::Diff { path, staged } => {
            let target = target.ok_or_else(|| Problem::Refused("沒有選資料夾".to_owned()))?;
            inspect::diff(target, path, *staged)
        }
        Source::Commit(hash) => {
            let target = target.ok_or_else(|| Problem::Refused("沒有選資料夾".to_owned()))?;
            inspect::show(target, hash)
        }
    }
}

fn row(line: &Line) -> ViewRow {
    let number = |one: Option<usize>| one.map_or_else(SharedString::new, |value| value.to_string().into());
    ViewRow {
        old: number(line.old),
        // 只看內容時行號放在左欄那一側就好
        new: number(line.new),
        text: line.text.replace('\t', "    ").into(),
        kind: match line.kind {
            Kind::Context => 0,
            Kind::Added => 1,
            Kind::Removed => 2,
            Kind::Note => 3,
        },
    }
}

/// 在中間欄打開；`line` 是要捲到的行（0 是不捲）
pub fn open(gui: &Gui, source: Source, line: i32) {
    let title = match &source {
        Source::File(file) => short(&gui.context.borrow(), file),
        Source::Diff { path, staged } => {
            format!("{path}（{}）", if *staged { "已暫存的改動" } else { "尚未暫存的改動" }).into()
        }
        Source::Commit(hash) => format!("commit {}", hash.get(..8).unwrap_or(hash)).into(),
    };
    let top = gui.inspector.borrow().target.as_ref().and_then(|one| one.top.clone());
    let whole = match &source {
        Source::File(file) => file.to_string_lossy().as_ref().into(),
        Source::Diff { path, .. } => {
            top.map_or_else(|| path.clone(), |top| top.join(path).to_string_lossy().into_owned()).into()
        }
        Source::Commit(hash) => SharedString::from(hash.as_str()),
    };
    let openable = !matches!(source, Source::Commit(_));
    let target = gui.inspector.borrow().target.clone();
    gui.inspector.borrow_mut().viewing = Some(source.clone());
    with_window(gui, |window, inspector| {
        inspector.set_view_title(title);
        inspector.set_view_path(whole);
        inspector.set_view_note("讀取中…".into());
        inspector.set_view_lines(list(Vec::new()));
        inspector.set_view_highlight(0);
        inspector.set_view_openable(openable);
        window.set_page(PAGE_VIEWER);
    });
    load(
        gui,
        Load::View,
        move || read(&source, target.as_ref()),
        move |done, outcome| {
            with_window(done, |_, inspector| match outcome {
                Ok(lines) => {
                    let columns = lines.iter().map(|one| one.text.chars().count()).max().unwrap_or_default();
                    inspector.set_view_columns(i32::try_from(columns).unwrap_or(i32::MAX));
                    inspector.set_view_note(if lines.is_empty() { "沒有內容".into() } else { SharedString::new() });
                    inspector.set_view_lines(list(lines.iter().map(row).collect()));
                    inspector.set_view_highlight(line);
                }
                Err(problem) => inspector.set_view_note(problem.to_string().into()),
            });
        },
    );
}

fn open_external(gui: &Gui) {
    let file = match &gui.inspector.borrow().viewing {
        Some(Source::File(file)) => Some(file.clone()),
        Some(Source::Diff { path, .. }) => {
            let state = gui.inspector.borrow();
            state.target.as_ref().and_then(|one| one.top.as_ref()).map(|top| top.join(path))
        }
        // commit 不是單一檔案，開整個資料夾
        Some(Source::Commit(_)) => gui.inspector.borrow().target.as_ref().map(|one| one.directory.clone()),
        None => None,
    };
    if let Some(file) = file {
        let outcome = inspect::open_file(&gui.context.borrow(), &file);
        with_window(gui, |_, inspector| {
            inspector.set_view_note(outcome.err().map_or_default(|problem| problem.to_string()).into());
        });
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    let viewing = Rc::clone(gui);
    inspector.on_open_external(move || open_external(&viewing));
    let close_view = Rc::clone(gui);
    inspector.on_close_view(move || with_window(&close_view, |shown, _| shown.set_page(0)));
}

/// 暫存或 commit 之後，開著的 diff 重讀
pub fn reload(gui: &Gui) {
    let viewing = gui.inspector.borrow().viewing.clone();
    let shown = gui.window.upgrade().is_some_and(|window| window.get_page() == PAGE_VIEWER);
    if shown && let Some(source @ Source::Diff { .. }) = viewing {
        open(gui, source, 0);
    }
}
