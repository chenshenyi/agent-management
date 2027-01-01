//! 選單列的每一項現在能不能按、有沒有打勾、叫什麼。只看 `Facts`，不碰視窗。

use slint::ComponentHandle as _;

use super::super::super::Gui;
use super::super::super::addons;
use super::super::super::ui::{AppWindow, DialogKind, Dialogs, Editor, Inspector};
use super::Action;
use crate::model::menubar::Command;
use am_core::locale::tr;
use am_core::trf;

/// 設定頁、檔案、用量頁、待處理頁在中間欄的編號（`ui/app.slint` 的 `page`）
pub(super) const SETTINGS_PAGE: i32 = 1;
pub(super) const VIEWER_PAGE: i32 = 2;
pub(super) const USAGE_PAGE: i32 = 3;
pub(super) const WAITING_PAGE: i32 = 4;

/// 開著的對話框
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Dialog {
    #[default]
    None,
    Jump,
    Other,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Session {
    pub running: bool,
    pub in_terminal: bool,
    pub quiet: bool,
}

/// 決定選單狀態要看的東西
#[derive(Debug, Clone, Default)]
#[expect(clippy::struct_excessive_bools, reason = "各自獨立的條件，一項看一個")]
pub(super) struct Facts {
    pub dialog: Dialog,
    /// 別的視窗（開檔案的面板等）在前面
    pub outside: bool,
    pub page: i32,
    /// 選到的資料夾、repo 或 worktree 是哪一種；沒選是空的
    pub place: String,
    /// 右側欄有資料夾
    pub folder: bool,
    pub folder_app: String,
    pub session: Option<Session>,
    pub left: bool,
    pub right: bool,
    /// 正在編輯文字檔
    pub editing: bool,
    /// 中間正在看工作的 log
    pub log: bool,
    /// 目前分頁裡的功能
    pub showing: Vec<String>,
    /// 現在有的功能
    pub tabs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Status {
    pub enabled: bool,
    pub checked: bool,
    /// 跟著狀態換的名稱；沒有的照原本的
    pub title: Option<String>,
}

#[expect(clippy::wildcard_enum_match_arm, reason = "跳轉以外的對話框都一樣")]
pub(super) fn facts(gui: &Gui, window: &AppWindow, outside: bool) -> Facts {
    let dialog = match window.global::<Dialogs<'_>>().get_kind() {
        DialogKind::None => Dialog::None,
        DialogKind::Jump => Dialog::Jump,
        _ => Dialog::Other,
    };
    let detail = window.get_detail();
    let inspector = window.global::<Inspector<'_>>();
    // AppKit 隨時會問，借不到就當沒有
    let folder = gui.inspector.try_borrow().is_ok_and(|state| state.directory().is_some());
    Facts {
        dialog,
        outside,
        page: window.get_page(),
        place: window.get_place().kind.to_string(),
        folder,
        folder_app: inspector.get_folder_app().to_string(),
        session: (!detail.id.is_empty()).then_some(Session {
            running: detail.running,
            in_terminal: detail.in_terminal,
            quiet: detail.quiet,
        }),
        left: inspector.get_left_open(),
        right: inspector.get_right_open(),
        editing: window.global::<Editor<'_>>().get_editing(),
        log: window.get_page() == VIEWER_PAGE && inspector.get_view_log(),
        showing: addons::tab::panes::ids(&inspector),
        tabs: addons::tab::every(gui).into_iter().map(|one| one.0).collect(),
    }
}

pub(super) fn status(action: &Action, facts: &Facts) -> Status {
    let command = match action {
        Action::Command(command) => *command,
        Action::Tab(name) => {
            let enabled = working(facts) && facts.tabs.contains(name);
            return Status { enabled, checked: facts.right && facts.showing.contains(name), title: None };
        }
    };
    Status { enabled: enabled(command, facts), checked: checked(command, facts), title: title(command, facts) }
}

/// 對話框與別的視窗開著時，不能在它背後操作
fn free(facts: &Facts) -> bool {
    !facts.outside && facts.dialog == Dialog::None
}

/// 設定頁佔用中間與右側欄
fn working(facts: &Facts) -> bool {
    free(facts) && facts.page != SETTINGS_PAGE
}

fn enabled(command: Command, facts: &Facts) -> bool {
    let (free, working) = (free(facts), working(facts));
    let session = facts.session.filter(|_| working);
    match command {
        Command::About
        | Command::Hide
        | Command::HideOthers
        | Command::ShowAll
        | Command::Quit
        | Command::Minimize
        | Command::Zoom
        | Command::BringAllToFront
        | Command::Documentation
        | Command::ReportIssue
        // 對話框與系統面板裡的欄位也要能編輯
        | Command::Undo
        | Command::Redo
        | Command::Cut
        | Command::Copy
        | Command::Paste
        | Command::SelectAll => true,
        Command::JumpPlaces | Command::JumpFiles | Command::JumpChats => {
            !facts.outside && facts.dialog != Dialog::Other
        }
        Command::Settings
        | Command::Extensions
        | Command::Shortcuts
        | Command::Usage
        | Command::Waiting
        | Command::AddFolder
        | Command::LeftSidebar
        | Command::Close => free,
        Command::RightSidebar | Command::NewWebPage => working,
        Command::NewSession => working && !facts.place.is_empty(),
        Command::NewTerminal | Command::OpenFolder => working && facts.folder,
        Command::NewWorktree => working && matches!(facts.place.as_str(), "repository" | "worktree"),
        Command::Find => free && (facts.editing || facts.log),
        Command::ViewInTerminal => session.is_some_and(|one| !one.in_terminal),
        Command::Stop => session.is_some_and(|one| one.running),
        Command::Rename | Command::Mute | Command::Branch | Command::Export => session.is_some(),
    }
}

#[expect(clippy::wildcard_enum_match_arm, reason = "只有幾項會打勾")]
fn checked(command: Command, facts: &Facts) -> bool {
    match command {
        Command::Mute => facts.session.is_some_and(|one| one.quiet),
        Command::Waiting => facts.page == WAITING_PAGE,
        Command::Usage => facts.page == USAGE_PAGE,
        _ => false,
    }
}

/// 跟著狀態換的名稱
#[expect(clippy::wildcard_enum_match_arm, reason = "只有幾項會換名稱")]
fn title(command: Command, facts: &Facts) -> Option<String> {
    match command {
        Command::LeftSidebar if facts.left => Some(tr("Collapse left sidebar").to_owned()),
        Command::RightSidebar if facts.right => Some(tr("Collapse right sidebar").to_owned()),
        Command::ViewInTerminal if facts.session.is_some_and(|one| one.running) => {
            Some(tr("Stop and view in terminal").to_owned())
        }
        Command::Find if facts.log => Some(tr("Find in this log").to_owned()),
        Command::OpenFolder if !facts.folder_app.is_empty() => {
            Some(trf!("Open folder in {app}", app = facts.folder_app))
        }
        _ => None,
    }
}
