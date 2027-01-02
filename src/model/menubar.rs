//! 螢幕頂端選單列的內容：有哪些選單、哪些項目、預設的快捷鍵（使用者改成什麼見 `shortcuts::bindings`）。視窗照這份建 `NSMenu`。
//! 右側欄的分頁是執行時才知道的，在 `Entry::Tabs` 的位置填入。

use super::shortcuts::key::{Key, command, optional, shifted};
use am_core::locale::{Msg, msg, msg_in};

/// 一個項目做什麼
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    About,
    Settings,
    Extensions,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
    NewSession,
    NewTerminal,
    NewWebPage,
    NewWorktree,
    AddFolder,
    OpenFolder,
    Close,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Find,
    LeftSidebar,
    RightSidebar,
    Waiting,
    Usage,
    JumpPlaces,
    JumpFiles,
    JumpChats,
    ViewInTerminal,
    Stop,
    Rename,
    Mute,
    Branch,
    Export,
    Minimize,
    Zoom,
    BringAllToFront,
    Documentation,
    Shortcuts,
    ReportIssue,
}

impl Command {
    pub const fn title(self) -> Msg {
        match self {
            Self::About => msg("About Agent Management"),
            Self::Settings => msg("Settings…"),
            Self::Extensions => msg("Extensions…"),
            Self::Hide => msg("Hide Agent Management"),
            Self::HideOthers => msg("Hide Others"),
            Self::ShowAll => msg("Show All"),
            Self::Quit => msg("Quit Agent Management"),
            Self::NewSession => msg("New session"),
            Self::NewTerminal => msg("New terminal"),
            Self::NewWebPage => msg("New web page"),
            Self::NewWorktree => msg("New worktree…"),
            Self::AddFolder => msg("Add folder…"),
            // 視窗上換成「用設定的 App 開」
            Self::OpenFolder => msg("Open folder"),
            Self::Close => msg("Close"),
            Self::Undo => msg("Undo"),
            Self::Redo => msg("Redo"),
            Self::Cut => msg("Cut"),
            Self::Copy => msg("Copy"),
            Self::Paste => msg("Paste"),
            Self::SelectAll => msg("Select All"),
            Self::Find => msg("Find in this file"),
            // 展開著時換成「Collapse …」
            Self::LeftSidebar => msg("Expand left sidebar"),
            Self::RightSidebar => msg("Expand right sidebar"),
            Self::Waiting => msg("Waiting for you"),
            Self::Usage => msg("Usage"),
            Self::JumpPlaces => msg("Jump to…"),
            Self::JumpFiles => msg("Go to file…"),
            Self::JumpChats => msg("Search all conversations"),
            Self::ViewInTerminal => msg("View in terminal"),
            Self::Stop => msg("Stop"),
            Self::Rename => msg("Rename…"),
            Self::Mute => msg("Mute notifications"),
            Self::Branch => msg("Branch the conversation…"),
            Self::Export => msg("Save conversation as Markdown…"),
            Self::Minimize => msg("Minimize"),
            Self::Zoom => msg("Zoom"),
            Self::BringAllToFront => msg("Bring All to Front"),
            Self::Documentation => msg("Documentation"),
            Self::Shortcuts => msg("Keyboard shortcuts"),
            Self::ReportIssue => msg("Report an issue"),
        }
    }

    /// 快捷鍵設定裡的代號；`None` 是不能改的（輸入框的編輯）或不需要的
    pub const fn id(self) -> Option<&'static str> {
        Some(match self {
            Self::About | Self::Undo | Self::Redo | Self::Cut | Self::Copy | Self::Paste | Self::SelectAll => {
                return None;
            }
            Self::Settings => "settings",
            Self::Extensions => "extensions",
            Self::Hide => "hide",
            Self::HideOthers => "hide-others",
            Self::ShowAll => "show-all",
            Self::Quit => "quit",
            Self::NewSession => "new-session",
            Self::NewTerminal => "new-terminal",
            Self::NewWebPage => "new-web-page",
            Self::NewWorktree => "new-worktree",
            Self::AddFolder => "add-folder",
            Self::OpenFolder => "open-folder",
            Self::Close => "close",
            Self::Find => "find",
            Self::LeftSidebar => "left-sidebar",
            Self::RightSidebar => "right-sidebar",
            Self::Waiting => "waiting",
            Self::Usage => "usage",
            Self::JumpPlaces => "jump-places",
            Self::JumpFiles => "jump-files",
            Self::JumpChats => "jump-chats",
            Self::ViewInTerminal => "view-in-terminal",
            Self::Stop => "stop",
            Self::Rename => "rename",
            Self::Mute => "mute",
            Self::Branch => "branch",
            Self::Export => "export",
            Self::Minimize => "minimize",
            Self::Zoom => "zoom",
            Self::BringAllToFront => "bring-all-to-front",
            Self::Documentation => "documentation",
            Self::Shortcuts => "shortcuts",
            Self::ReportIssue => "report-issue",
        })
    }

    /// 預設的快捷鍵
    #[expect(clippy::wildcard_enum_match_arm, reason = "多數項目沒有快捷鍵")]
    pub const fn key(self) -> Option<Key> {
        Some(match self {
            Self::Settings => command(','),
            Self::Quit => command('q'),
            Self::Hide => command('h'),
            Self::HideOthers => optional('h'),
            Self::Minimize => command('m'),
            Self::Close => command('w'),
            Self::Undo => command('z'),
            Self::Redo => shifted('z'),
            Self::Cut => command('x'),
            Self::Copy => command('c'),
            Self::Paste => command('v'),
            Self::SelectAll => command('a'),
            Self::Find => command('f'),
            Self::JumpPlaces => command('k'),
            Self::JumpFiles => command('p'),
            Self::JumpChats => shifted('f'),
            _ => return None,
        })
    }

    #[expect(clippy::wildcard_enum_match_arm, reason = "多數項目不屬於 plugin")]
    /// 屬於哪個 plugin：移除了就不列；空的一直都在
    pub const fn plugin(self) -> &'static str {
        match self {
            Self::NewWebPage => "webview",
            Self::Waiting | Self::Mute => "attention",
            Self::Usage => "usage",
            Self::JumpPlaces | Self::JumpFiles => "jump",
            Self::JumpChats => "chats",
            Self::Branch => "branch",
            Self::Export => "export",
            _ => "",
        }
    }
}

/// 選單裡的一格
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Item(Command),
    Separator,
    /// 系統的「服務」子選單
    Services,
    /// 右側欄的分頁
    Tabs,
}

/// 第幾個選單有特別的身分：系統會自己往裡面加東西
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Plain,
    Window,
    Help,
}

#[derive(Debug, Clone, Copy)]
pub struct Menu {
    pub title: Msg,
    pub role: Role,
    pub entries: &'static [Entry],
}

use Command as C;
use Entry::{Item as I, Separator as S};

const fn plain(title: Msg, entries: &'static [Entry]) -> Menu {
    Menu { title, role: Role::Plain, entries }
}

/// 第一個是以 App 命名的選單
pub const MENUS: [Menu; 7] = [
    plain(
        msg("Agent Management"),
        &[
            I(C::About),
            S,
            I(C::Settings),
            I(C::Extensions),
            S,
            Entry::Services,
            S,
            I(C::Hide),
            I(C::HideOthers),
            I(C::ShowAll),
            S,
            I(C::Quit),
        ],
    ),
    plain(
        msg("File"),
        &[
            I(C::NewSession),
            I(C::NewTerminal),
            I(C::NewWebPage),
            I(C::NewWorktree),
            S,
            I(C::AddFolder),
            I(C::OpenFolder),
            S,
            I(C::Close),
        ],
    ),
    plain(
        msg("Edit"),
        &[I(C::Undo), I(C::Redo), S, I(C::Cut), I(C::Copy), I(C::Paste), I(C::SelectAll), S, I(C::Find)],
    ),
    plain(
        msg("View"),
        &[
            I(C::LeftSidebar),
            I(C::RightSidebar),
            S,
            Entry::Tabs,
            S,
            I(C::Waiting),
            I(C::Usage),
            S,
            I(C::JumpPlaces),
            I(C::JumpFiles),
            I(C::JumpChats),
        ],
    ),
    plain(
        msg_in("menu bar", "Session"),
        &[I(C::ViewInTerminal), I(C::Stop), S, I(C::Rename), I(C::Mute), I(C::Branch), I(C::Export)],
    ),
    Menu { title: msg("Window"), role: Role::Window, entries: &[I(C::Minimize), I(C::Zoom), S, I(C::BringAllToFront)] },
    Menu { title: msg("Help"), role: Role::Help, entries: &[I(C::Documentation), I(C::Shortcuts), I(C::ReportIssue)] },
];
