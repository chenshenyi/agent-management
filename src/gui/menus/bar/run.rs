//! 選單列的項目按下去：呼叫跟視窗按鈕同一個函式。系統自己做的項目與「編輯」的幾項在 `native`。

use slint::ComponentHandle as _;

use super::super::super::addons;
use super::super::super::ui::{AppWindow, Inspector, Jump, Settings, Terminal, Usage, Web};
use super::super::super::{Gui, inspector, terminal, web};
use super::Action;
use super::status::{SETTINGS_PAGE, USAGE_PAGE, VIEWER_PAGE, WAITING_PAGE, facts, status};
use crate::actions::inspect::open_url;
use crate::model::menubar::Command;
use crate::model::panel::{EditAction, Side};

const DOCUMENTATION: &str = "https://github.com/chenshenyi/agent-management/tree/master/docs/guide";
const ISSUES: &str = "https://github.com/chenshenyi/agent-management/issues/new";

/// 做這一項；現在不能按的什麼都不做。回傳要不要接著關視窗（中間沒有網頁或終端機可以關）
pub(super) fn run(gui: &Gui, action: &Action) -> bool {
    let Some(window) = gui.window.upgrade() else {
        return false;
    };
    if !status(action, &facts(gui, &window, false)).enabled {
        return false;
    }
    match action {
        Action::Tab(name) => {
            addons::tab::choose(gui, name);
            inspector::set_sidebar(gui, Side::Right, true);
        }
        Action::Command(Command::Close) => return !close_middle(gui, &window),
        Action::Command(command) => command_run(gui, &window, *command),
    }
    false
}

/// 收掉中間開著的東西：設定、檔案、用量與待處理的頁面，或網頁與終端機；都沒有回傳 false
fn close_middle(gui: &Gui, window: &AppWindow) -> bool {
    match window.get_page() {
        0 => {}
        // 設定的三個入口按第二次就是收起來，走同一條路才會照樣存好
        SETTINGS_PAGE => {
            let settings = window.global::<Settings<'_>>();
            if settings.get_in_plugins() {
                window.invoke_plugins();
            } else if settings.get_section() == "shortcuts" {
                window.invoke_shortcuts();
            } else {
                window.invoke_settings();
            }
            return true;
        }
        VIEWER_PAGE => {
            window.global::<Inspector<'_>>().invoke_close_view();
            return true;
        }
        _ => {
            window.set_page(0);
            return true;
        }
    }
    let shown = window.global::<Web<'_>>().get_current();
    if !shown.is_empty() {
        web::row_action(gui, &shown, "close");
        return true;
    }
    let running = window.global::<Terminal<'_>>().get_current();
    if !running.is_empty() {
        terminal::row_action(gui, &running, "close");
        return true;
    }
    false
}

#[expect(clippy::wildcard_enum_match_arm, reason = "其他幾項由 `native` 或 `run` 處理")]
fn command_run(gui: &Gui, window: &AppWindow, command: Command) {
    let inspector = window.global::<Inspector<'_>>();
    let settings = window.global::<Settings<'_>>();
    // 設定的三個入口按第二次是收起來，選單列只負責打開
    let at = |plugins: bool, shortcuts: bool| {
        window.get_page() == SETTINGS_PAGE
            && settings.get_in_plugins() == plugins
            && (settings.get_section() == "shortcuts") == shortcuts
    };
    let row = |name: &str| window.invoke_row_action(window.get_selected(), name.into());
    let flip = |page: i32| window.set_page(if window.get_page() == page { 0 } else { page });
    match command {
        Command::Settings if !at(false, false) => window.invoke_settings(),
        Command::Extensions if !(window.get_page() == SETTINGS_PAGE && settings.get_in_plugins()) => {
            window.invoke_plugins();
        }
        Command::Shortcuts if !at(false, true) => window.invoke_shortcuts(),
        Command::NewSession => window.invoke_open_session(),
        Command::NewTerminal => window.invoke_open_terminal(),
        Command::NewWebPage => window.global::<Web<'_>>().invoke_act("new".into()),
        Command::NewWorktree => window.invoke_new_worktree(),
        Command::AddFolder => window.invoke_add_root(),
        Command::OpenFolder => inspector::open_folder(gui),
        Command::Find => inspector::edit_file(gui, EditAction::Find, None),
        Command::LeftSidebar => {
            inspector.set_left_open(!inspector.get_left_open());
            inspector.invoke_layout_changed();
        }
        Command::RightSidebar => {
            inspector.set_right_open(!inspector.get_right_open());
            inspector.invoke_layout_changed();
        }
        Command::Waiting => flip(WAITING_PAGE),
        Command::Usage => {
            flip(USAGE_PAGE);
            if window.get_page() == USAGE_PAGE {
                window.global::<Usage<'_>>().invoke_reload();
            }
        }
        Command::JumpPlaces => window.global::<Jump<'_>>().invoke_open("places".into()),
        Command::JumpFiles => window.global::<Jump<'_>>().invoke_open("files".into()),
        Command::JumpChats => window.global::<Jump<'_>>().invoke_open("chats".into()),
        Command::ViewInTerminal => window.invoke_open(),
        Command::Stop => window.invoke_stop(),
        Command::Rename => row("rename"),
        Command::Mute => row(if window.get_detail().quiet { "unmute" } else { "mute" }),
        Command::Branch => row("branch"),
        Command::Export => row("export"),
        Command::Documentation | Command::ReportIssue => {
            let address = if command == Command::Documentation { DOCUMENTATION } else { ISSUES };
            if let Err(problem) = open_url(address) {
                gui.say(&problem.to_string());
            }
        }
        _ => {}
    }
}
