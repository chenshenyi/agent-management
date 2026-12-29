//! 右側欄正在看的資料夾的幾個動作：用設定的 App 開、拷貝完整路徑、開單純的終端機。

use crate::actions::session::open;
use crate::actions::web::terminals;
use crate::gui::{Gui, terminal};
use crate::model::panel::Terminal as Request;
use am_core::trf;

/// 用設定的 App 開
pub fn open_folder(gui: &Gui) {
    let Some(directory) = gui.inspector.borrow().directory() else {
        return;
    };
    if let Err(problem) = open::folder(&gui.context.borrow(), &directory) {
        gui.say(&problem.to_string());
    }
}

/// 把完整路徑放進剪貼簿
pub fn copy_folder_path(gui: &Gui) {
    let Some(directory) = gui.inspector.borrow().directory() else {
        return;
    };
    match open::copy_path(&directory) {
        Ok(path) => gui.say(&trf!("Copied: {path}", path)),
        Err(problem) => gui.say(&problem.to_string()),
    }
}

/// 開單純的終端機：視窗裡的，移除了「終端機」就用設定的 App
pub fn open_terminal(gui: &Gui) {
    let Some(directory) = gui.inspector.borrow().directory() else {
        return;
    };
    if gui.enabled(terminals::PLUGIN) {
        return terminal::act(gui, Request::New { directory });
    }
    if let Err(problem) = open::shell(&gui.context.borrow(), &directory) {
        gui.say(&problem.to_string());
    }
}
