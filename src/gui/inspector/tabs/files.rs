//! 文件分頁。

use std::path::Path;
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _};

use super::ops;
use crate::actions::inspect::{self, View};
use crate::actions::session::open;
use crate::gui::Gui;
use crate::gui::inspector::{Load, finished_reading, load, selection, started_reading, viewer, with_window};
use crate::gui::main::view::sync;
use crate::gui::ui::{AppWindow, FileRow, Inspector};
use am_explorer::files::Entry;
use am_explorer::git::changes::Status;
use am_explorer::relative::parent_of;

pub const fn status_code(status: Option<Status>) -> i32 {
    match status {
        None => 0,
        Some(Status::Ignored) => 1,
        Some(Status::Untracked) => 2,
        Some(Status::Added) => 3,
        Some(Status::Renamed) => 4,
        Some(Status::Modified) => 5,
        Some(Status::Deleted) => 6,
        Some(Status::Conflict) => 7,
    }
}

fn row(entry: &Entry) -> FileRow {
    FileRow {
        path: entry.path.as_str().into(),
        name: entry.name.as_str().into(),
        depth: i32::try_from(entry.depth).unwrap_or(i32::MAX),
        directory: entry.directory,
        expanded: entry.expanded,
        status: status_code(entry.status),
        letter: entry.status.map_or("", Status::letter).into(),
        shade: 0,
    }
}

fn show(gui: &Gui, rows: Vec<FileRow>, note: &str) {
    with_window(gui, |_, inspector| {
        // 內容沒變就不換清單，捲動位置才不會跳掉
        let current = inspector.get_files();
        if current.row_count() != rows.len() || current.iter().zip(&rows).any(|(old, new)| old != *new) {
            sync(&inspector.get_files(), rows, PartialEq::eq, |new| inspector.set_files(new));
        }
        inspector.set_files_note(note.into());
    });
    selection::paint(gui);
}

pub fn clear(gui: &Gui) {
    show(gui, Vec::new(), "");
}

pub fn load_tree(gui: &Gui) {
    let Some(target) = gui.inspector.borrow().target.clone() else {
        return;
    };
    let mut view = View { expanded: gui.inspector.borrow().expanded.clone(), ..View::default() };
    with_window(gui, |_, inspector| {
        view.changed_only = inspector.get_changed_only();
        view.filter = inspector.get_filter().into();
    });
    started_reading(gui);
    load(
        gui,
        Load::Files,
        move || inspect::files(&target, &view),
        |done, outcome| {
            finished_reading(done);
            match outcome {
                Ok((entries, truncated)) => {
                    let note = if truncated { "太多，只列前面的" } else { "" };
                    show(done, entries.iter().map(row).collect(), note);
                }
                Err(problem) => show(done, Vec::new(), &problem.to_string()),
            }
        },
    );
}

fn open_deleted(gui: &Gui, file: &Path) {
    let top = gui.inspector.borrow().target.as_ref().and_then(|one| one.top.clone());
    let Some(relative) =
        top.and_then(|top| file.strip_prefix(top).ok().map(|path| path.to_string_lossy().into_owned()))
    else {
        return;
    };
    viewer::open(gui, viewer::Source::Diff { path: relative, staged: false }, 0);
}

fn clicked(gui: &Gui, path: &str, directory: bool) {
    selection::select(gui, |selected| path.clone_into(&mut selected.file));
    if directory {
        {
            let mut state = gui.inspector.borrow_mut();
            if !state.expanded.remove(path) {
                state.expanded.insert(path.to_owned());
            }
        }
        load_tree(gui);
    } else {
        let file = gui.inspector.borrow().target.as_ref().map(|target| target.directory.join(path));
        match file {
            Some(file) if file.exists() => viewer::open(gui, viewer::Source::File(file), 0),
            // 已經刪掉的檔案沒有內容可讀，看它刪掉了什麼
            Some(file) => open_deleted(gui, &file),
            None => {}
        }
    }
}

/// 用設定的 App 開右側欄正在看的資料夾：選到 session 時是它的工作目錄
pub fn open_folder(gui: &Gui) {
    let Some(directory) = gui.inspector.borrow().target.as_ref().map(|target| target.directory.clone()) else {
        return;
    };
    if let Err(problem) = open::folder(&gui.context.borrow(), &directory) {
        gui.say(&problem.to_string());
    }
}

/// 把右側欄正在看的資料夾的完整路徑放進剪貼簿
pub fn copy_folder_path(gui: &Gui) {
    let Some(directory) = gui.inspector.borrow().target.as_ref().map(|target| target.directory.clone()) else {
        return;
    };
    match open::copy_path(&directory) {
        Ok(path) => gui.say(&format!("已拷貝：{path}")),
        Err(problem) => gui.say(&problem.to_string()),
    }
}

/// 在右側欄正在看的資料夾開單純的終端機
pub fn open_terminal(gui: &Gui) {
    let Some(directory) = gui.inspector.borrow().target.as_ref().map(|target| target.directory.clone()) else {
        return;
    };
    if let Err(problem) = open::shell(&gui.context.borrow(), &directory) {
        gui.say(&problem.to_string());
    }
}

/// 清單第 `index` 列的路徑與是不是資料夾
fn moving_row(gui: &Gui, index: usize) -> Option<(String, bool)> {
    let window = gui.window.upgrade()?;
    let row = window.global::<Inspector<'_>>().get_files().row_data(index)?;
    Some((row.path.to_string(), row.directory))
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    let file_clicked = Rc::clone(gui);
    inspector.on_file_clicked(move |path, directory| clicked(&file_clicked, &path, directory));
    let opening = Rc::clone(gui);
    inspector.on_open_folder(move || open_folder(&opening));
    let moving = Rc::clone(gui);
    inspector.on_move_file(move |from, row| {
        // 落在資料夾上就放進去，落在檔案上放在它旁邊，超出清單是根目錄
        let target = usize::try_from(row).ok().and_then(|index| moving_row(&moving, index));
        let folder = target.map_or_else(
            String::new,
            |(path, directory)| {
                if directory { path } else { parent_of(&path).to_owned() }
            },
        );
        ops::move_into(&moving, &from, &folder);
    });
    let filter_changed = Rc::clone(gui);
    inspector.on_filter_changed(move || load_tree(&filter_changed));
}
