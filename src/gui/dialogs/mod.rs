//! 蓋在視窗上的對話框：新增 worktree、repo 的 worktree 位置、總設定。

mod settings;
mod worktree;

use std::collections::BTreeMap;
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
    /// 位置設定的 repo
    repository: PathBuf,
    files: BTreeMap<String, String>,
    /// 開著總設定時選單上的終端機，順序跟下拉選單一樣（不含最後的自訂指令）
    terminals: Vec<String>,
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

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    worktree::bind(window, gui);
    settings::bind(window, gui);
}
