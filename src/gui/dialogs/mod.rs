//! 蓋在視窗上的對話框：新增與移除 worktree。

mod rename;
mod worktree;

use std::path::PathBuf;
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::Gui;
use super::ui::{AppWindow, DialogKind, Dialogs};
use crate::system::problem::Outcome;

/// 開著的對話框背後的資料
#[derive(Debug, Default)]
pub struct State {
    /// 新增 worktree 的 repo 選項
    repositories: Vec<PathBuf>,
    parent: Option<PathBuf>,
    /// 等確認移除的 worktree
    removal: PathBuf,
    /// 改名中的 session
    renaming: Option<String>,
}

fn open(window: &AppWindow, kind: DialogKind) {
    let dialogs = window.global::<Dialogs<'_>>();
    dialogs.set_message(SharedString::new());
    dialogs.set_kind(kind);
}

fn close(window: &AppWindow) {
    window.global::<Dialogs<'_>>().set_kind(DialogKind::None);
}

/// 成功就回傳值；失敗把原因顯示在對話框裡
fn check<T>(window: &AppWindow, outcome: Outcome<T>) -> Option<T> {
    let message = outcome.as_ref().err().map_or_else(String::new, ToString::to_string);
    window.global::<Dialogs<'_>>().set_message(message.into());
    outcome.ok()
}

pub use rename::open_for_selected as open_rename;

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    worktree::bind(window, gui);
    rename::bind(window, gui);
}
