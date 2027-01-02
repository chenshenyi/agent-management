//! 蓋在視窗上的對話框：新增與移除 worktree。

mod choose;
pub mod clean;
pub mod conversation;
pub mod delete;
pub mod jump;
mod pick;
mod prompt;
mod session;
pub mod trust;
pub mod worktree;

use std::path::PathBuf;
use std::rc::Rc;

use i_slint_core::window::{WindowInner, WindowKind};
use slint::{ComponentHandle as _, SharedString};

use super::Gui;
use super::inspector::Removal;
use super::settings::claude;
use super::ui::{AppWindow, DialogKind, Dialogs};
use am_core::problem::Outcome;
use am_plugin::Choose;

/// 開著的對話框背後的資料
#[derive(Debug, Default)]
pub struct State {
    /// 新增 worktree 的 repo 選項
    repositories: Vec<PathBuf>,
    parent: Option<PathBuf>,
    /// 等確認移除的 worktree
    removal: PathBuf,
    /// 輸入名稱的對話框按下儲存後要做的事
    prompt: Option<Prompt>,
    /// 確認對話框按下確定後要做的事
    confirm: Option<Confirm>,
    /// 等使用者決定要不要信任資料夾的那件事
    trust: Option<trust::Pending>,
    /// 正在挑的清單
    choose: Option<(String, Choose)>,
    /// 正在清理哪個資料夾底下的 worktree；沒有是全部
    clean: Option<PathBuf>,
}

#[cfg(test)]
impl State {
    pub const fn confirm(&self) -> Option<&Confirm> {
        self.confirm.as_ref()
    }

    pub const fn cleaning(&self) -> Option<&PathBuf> {
        self.clean.as_ref()
    }
}

/// 輸入名稱的對話框接下來要做的事；字串是對象（session 的 id）
#[derive(Debug, Clone)]
pub enum Prompt {
    RenameSession(String),
    /// 這個 worktree（或 repo）上的備註
    Note(PathBuf),
    /// 分頁 plugin 要的名稱：填好送回它的動作與對象
    Plugin {
        name: String,
        action: String,
        item: String,
    },
}

/// 確認對話框接下來要做的事
#[derive(Debug, Clone)]
pub enum Confirm {
    /// 刪掉歷史對話或側欄的紀錄
    Delete(delete::Plan),
    /// 離開設定頁，放棄沒儲存的改動
    DiscardSettings,
    /// 關掉視窗再開一次
    Restart,
    /// 結束 App
    Quit,
    /// 安裝看過的那個 plugin（在 `addons::State::pending`）
    InstallPlugin,
    /// 看書籤 extension 的安裝預覽（原本內建）
    OfferBookmarks,
    /// 設定頁「Claude Code」要使用者確認的動作
    Claude { page: claude::Page, action: String, item: String },
    /// 關掉還有程式在跑的終端機（id）
    CloseTerminal(String),
    /// 刪掉網頁存在這個 App 的所有資料
    ClearWebsites,
    /// 刪掉表格的一列或一欄
    Sheet(Removal),
    /// 分頁 plugin 要使用者確認的動作
    Plugin { name: String, action: String, item: String },
    /// 把這個 worktree 接到父分支最新的位置
    Restack(PathBuf),
}

pub fn open(window: &AppWindow, kind: DialogKind) {
    let dialogs = window.global::<Dialogs<'_>>();
    dialogs.set_message(SharedString::new());
    dialogs.set_kind(kind);
}

pub fn close(window: &AppWindow) {
    window.global::<Dialogs<'_>>().set_kind(DialogKind::None);
}

/// 按 Esc 等於按「取消」；回傳有沒有用掉這個按鍵。
///
/// 在按鍵進 Slint 之前就接：對話框不必搶焦點，取消之後游標還在原來的輸入框。
/// 對話框裡的下拉選單開著時不接，Slint 自己會先關它
pub fn escape(window: &AppWindow) -> bool {
    let dialogs = window.global::<Dialogs<'_>>();
    let stays = match dialogs.get_kind() {
        // 快速跳轉與信任資料夾自己處理 Esc
        DialogKind::None | DialogKind::Jump | DialogKind::Trust => true,
        // 「取消」一直按得下去的
        DialogKind::Install
        | DialogKind::Session
        | DialogKind::Choose
        | DialogKind::Aside
        | DialogKind::Branch
        | DialogKind::Context => false,
        // 做到一半不能關
        DialogKind::Worktree
        | DialogKind::Removal
        | DialogKind::Prompt
        | DialogKind::Confirm
        | DialogKind::Clean
        | DialogKind::Cookies => dialogs.get_busy(),
    };
    let listing = || {
        let popups = WindowInner::from_pub(window.window()).active_popups();
        popups.iter().any(|one| !matches!(one.window_kind, WindowKind::ToolTip))
    };
    if stays || listing() {
        return false;
    }
    close(window);
    true
}

/// 成功就回傳值；失敗把原因顯示在對話框裡
pub fn check<T>(window: &AppWindow, outcome: Outcome<T>) -> Option<T> {
    let message = outcome.as_ref().err().map_or_else(String::new, ToString::to_string);
    window.global::<Dialogs<'_>>().set_message(message.into());
    outcome.ok()
}

pub use choose::ask as ask_choice;
pub use pick::set as set_pick;
pub use pick::{handle as handle_pick, toggle as toggle_pick};
pub use prompt::{ask_confirm, ask_name, open_rename_session as open_rename};
pub use session::open_new as open_new_session;

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    worktree::bind(window, gui);
    clean::bind(window, gui);
    conversation::context::bind(window, gui);
    conversation::aside::bind(window, gui);
    conversation::branch::bind(window, gui);
    prompt::bind(window, gui);
    session::bind(window, gui);
    pick::bind(window, gui);
    choose::bind(window, gui);
    jump::bind(window, gui);
    trust::bind(window, gui);
}
