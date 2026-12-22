//! 右側欄正在看的資料夾的幾個動作：用設定的 App 開、拷貝完整路徑、開單純的終端機。

use std::path::PathBuf;

use crate::actions::session::open;
use crate::gui::Gui;
use am_core::trf;

/// 右側欄正在看的資料夾；選到 session 時是它的工作目錄
fn directory(gui: &Gui) -> Option<PathBuf> {
    gui.inspector.borrow().target.as_ref().map(|target| target.directory.clone())
}

/// 用設定的 App 開
pub fn open_folder(gui: &Gui) {
    let Some(directory) = directory(gui) else {
        return;
    };
    if let Err(problem) = open::folder(&gui.context.borrow(), &directory) {
        gui.say(&problem.to_string());
    }
}

/// 把完整路徑放進剪貼簿
pub fn copy_folder_path(gui: &Gui) {
    let Some(directory) = directory(gui) else {
        return;
    };
    match open::copy_path(&directory) {
        Ok(path) => gui.say(&trf!("Copied: {path}", path)),
        Err(problem) => gui.say(&problem.to_string()),
    }
}

/// 開單純的終端機
pub fn open_terminal(gui: &Gui) {
    let Some(directory) = directory(gui) else {
        return;
    };
    if let Err(problem) = open::shell(&gui.context.borrow(), &directory) {
        gui.say(&problem.to_string());
    }
}
