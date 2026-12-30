//! 螢幕頂端選單列的內容：有哪些選單、哪些項目、快捷鍵。視窗照這份建 `NSMenu`，快捷鍵清單也用同一份按鍵。
//! 右側欄的分頁是執行時才知道的，在 `Entry::Tabs` 的位置填入。

use am_core::locale::{Msg, msg, msg_in};

/// 一組快捷鍵，一律含 Cmd
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    /// 給使用者看的寫法
    pub label: &'static str,
    /// `NSMenuItem` 的 `keyEquivalent`：有 Shift 的用大寫
    pub letter: &'static str,
    pub shift: bool,
    pub option: bool,
}

const fn command(label: &'static str, letter: &'static str) -> Key {
    Key { label, letter, shift: false, option: false }
}

const fn shifted(label: &'static str, letter: &'static str) -> Key {
    Key { label, letter, shift: true, option: false }
}

pub const SETTINGS: Key = command("Cmd+,", ",");
pub const QUIT: Key = command("Cmd+Q", "q");
pub const HIDE: Key = command("Cmd+H", "h");
pub const HIDE_OTHERS: Key = Key { label: "Cmd+Option+H", letter: "h", shift: false, option: true };
pub const MINIMIZE: Key = command("Cmd+M", "m");
pub const CLOSE: Key = command("Cmd+W", "w");
pub const UNDO: Key = command("Cmd+Z", "z");
pub const REDO: Key = shifted("Shift+Cmd+Z", "Z");
pub const CUT: Key = command("Cmd+X", "x");
pub const COPY: Key = command("Cmd+C", "c");
pub const PASTE: Key = command("Cmd+V", "v");
pub const SELECT_ALL: Key = command("Cmd+A", "a");
pub const FIND: Key = command("Cmd+F", "f");
pub const JUMP_PLACES: Key = command("Cmd+K", "k");
pub const JUMP_FILES: Key = command("Cmd+P", "p");
pub const JUMP_CHATS: Key = shifted("Shift+Cmd+F", "F");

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

    #[expect(clippy::wildcard_enum_match_arm, reason = "多數項目沒有快捷鍵")]
    pub const fn key(self) -> Option<Key> {
        Some(match self {
            Self::Settings => SETTINGS,
            Self::Quit => QUIT,
            Self::Hide => HIDE,
            Self::HideOthers => HIDE_OTHERS,
            Self::Minimize => MINIMIZE,
            Self::Close => CLOSE,
            Self::Undo => UNDO,
            Self::Redo => REDO,
            Self::Cut => CUT,
            Self::Copy => COPY,
            Self::Paste => PASTE,
            Self::SelectAll => SELECT_ALL,
            Self::Find => FIND,
            Self::JumpPlaces => JUMP_PLACES,
            Self::JumpFiles => JUMP_FILES,
            Self::JumpChats => JUMP_CHATS,
            _ => return None,
        })
    }

    #[expect(clippy::wildcard_enum_match_arm, reason = "多數項目不屬於 plugin")]
    /// 屬於哪個 plugin：移除了就不列；空的一直都在
    pub const fn plugin(self) -> &'static str {
        match self {
            Self::NewWebPage => "webview",
            Self::Find => "text-edit",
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

#[cfg(test)]
mod tests {
    use super::{Entry, MENUS};

    #[test]
    fn no_two_items_share_a_shortcut() {
        let entries = MENUS.iter().flat_map(|menu| menu.entries);
        let keys: Vec<_> = entries
            .filter_map(|entry| match entry {
                Entry::Item(command) => command.key(),
                Entry::Separator | Entry::Services | Entry::Tabs => None,
            })
            .collect();
        for (at, key) in keys.iter().enumerate() {
            let same = |other: &&super::Key| (other.letter, other.option) == (key.letter, key.option);
            assert!(!keys.iter().skip(at + 1).any(|other| same(&other)), "{}", key.label);
        }
    }
}
