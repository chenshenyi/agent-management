//! 鍵盤與滑鼠的快捷操作一覽：設定的「快捷鍵」頁與命令列的 `shortcuts` 都照這張表。
//! 能改的寫動作的代號（[`bindings`]），其他的寫死在各處的畫面裡，改了要一起改這裡。

pub mod bindings;
pub mod key;

use super::menubar::Command;
use super::plugins;
use crate::system::config::Config;
use am_core::locale::{Msg, fixed, msg};
use bindings::Bindings;

#[derive(Debug, Clone, Copy)]
enum Keys {
    /// 不能改的
    Fixed(Msg),
    /// 動作的代號
    Bound(&'static str),
}

#[derive(Debug, Clone, Copy)]
pub struct Shortcut {
    /// 屬於哪個 plugin；空的一直都在
    plugin: &'static str,
    keys: Keys,
    pub action: Msg,
}

impl Shortcut {
    /// 能改的動作代號
    pub const fn id(&self) -> Option<&'static str> {
        match self.keys {
            Keys::Bound(id) => Some(id),
            Keys::Fixed(_) => None,
        }
    }

    /// 現在的按鍵；空的是沒有
    pub fn keys(&self, bindings: &Bindings) -> String {
        match self.keys {
            Keys::Fixed(keys) => keys.tr().to_owned(),
            Keys::Bound(id) => bindings.label(id),
        }
    }
}

/// 在哪裡有效，與那裡的快捷操作
#[derive(Debug, Clone, Copy)]
struct Place {
    title: Msg,
    shortcuts: &'static [Shortcut],
}

const fn key(keys: &'static str, action: Msg) -> Shortcut {
    Shortcut { plugin: "", keys: Keys::Fixed(fixed(keys)), action }
}

const fn click(keys: Msg, action: Msg) -> Shortcut {
    Shortcut { plugin: "", keys: Keys::Fixed(keys), action }
}

const fn bound(id: &'static str, action: Msg) -> Shortcut {
    Shortcut { plugin: "", keys: Keys::Bound(id), action }
}

/// 選單列的項目，名稱跟選單上一樣
const fn menu(command: Command) -> Shortcut {
    let keys = match command.id() {
        Some(id) => Keys::Bound(id),
        None => Keys::Fixed(fixed("")),
    };
    Shortcut { plugin: command.plugin(), keys, action: command.title() }
}

const fn of(plugin: &'static str, shortcut: Shortcut) -> Shortcut {
    Shortcut { plugin, ..shortcut }
}

/// 現在有效的：移除掉的 plugin 的不算，一個都不剩的地方也不列
pub fn places(config: &Config) -> Vec<(Msg, Vec<&'static Shortcut>)> {
    let kept = |one: &&Shortcut| one.plugin.is_empty() || plugins::enabled(config, one.plugin);
    let all = PLACES.iter().map(|place| (place.title, place.shortcuts.iter().filter(kept).collect::<Vec<_>>()));
    all.filter(|(_, shortcuts)| !shortcuts.is_empty()).collect()
}

/// 一個能改的動作叫什麼
fn title(id: &str) -> Option<Msg> {
    PLACES.iter().flat_map(|place| place.shortcuts).find(|one| one.id() == Some(id)).map(|one| one.action)
}

/// 能改的排前面
const PLACES: [Place; 9] = [
    Place {
        title: msg("Anywhere"),
        shortcuts: &[
            bound("settings", msg("Open the settings")),
            bound("close", msg("Close the page, web page or terminal shown, otherwise the window")),
            bound("minimize", msg("Minimize the window")),
            bound("hide", msg("Hide the app")),
            bound("hide-others", msg("Hide the other apps")),
            bound("quit", msg("Quit")),
            of("jump", bound("jump-places", msg("Go to a folder, repo, worktree or session"))),
            of("jump", bound("jump-files", msg("Go to a file in the selected folder"))),
            of("chats", bound("jump-chats", msg("Search what was said in all conversations"))),
            of(
                "pick",
                bound("pick", msg("Turn the debugging picker on or off: click anything and type the change you want")),
            ),
            of("pick", key("Esc", msg("Leave the debugging picker"))),
        ],
    },
    Place {
        title: msg("More in the menu bar"),
        shortcuts: &[
            menu(Command::NewSession),
            menu(Command::NewTerminal),
            menu(Command::NewWebPage),
            menu(Command::NewWorktree),
            menu(Command::AddFolder),
            menu(Command::OpenFolder),
            bound("left-sidebar", msg("Show or hide the left sidebar")),
            bound("right-sidebar", msg("Show or hide the right sidebar")),
            menu(Command::Waiting),
            menu(Command::Usage),
            menu(Command::ViewInTerminal),
            menu(Command::Stop),
            menu(Command::Rename),
            menu(Command::Mute),
            menu(Command::Branch),
            menu(Command::Export),
            menu(Command::Extensions),
            menu(Command::ShowAll),
            menu(Command::Zoom),
            menu(Command::BringAllToFront),
            menu(Command::Documentation),
            menu(Command::Shortcuts),
            menu(Command::ReportIssue),
        ],
    },
    Place {
        title: msg("Text editing"),
        shortcuts: &[
            of("text-edit", bound("save", msg("Save and keep editing"))),
            of("text-edit", key("Tab", msg("Insert two spaces"))),
            bound("find", msg("Find in this file or log")),
            of("text-edit", bound("find-next", msg("Go to the next match"))),
            of("text-edit", bound("find-previous", msg("Go to the previous match"))),
            of("text-edit", key("Enter, Shift+Enter", msg("In the find field: go to the next or previous match"))),
            of("text-edit", key("Esc", msg("Close the find field"))),
        ],
    },
    Place {
        title: msg("Web page"),
        shortcuts: &[
            of("webview", bound("web-address", msg("Type an address"))),
            of("webview", bound("web-reload", msg("Reload"))),
            of("webview", bound("web-back", msg("Back"))),
            of("webview", bound("web-forward", msg("Forward"))),
        ],
    },
    Place {
        title: msg("Message box"),
        shortcuts: &[
            key("Shift+Enter", msg("Send; queues the message while the agent is running")),
            key("Enter", msg("New line")),
        ],
    },
    Place {
        title: msg("Completing / and @"),
        shortcuts: &[
            of("completion", key("↑ ↓", msg("Choose from the list"))),
            of("completion", key("Enter, Tab", msg("Insert the chosen one"))),
            of("completion", key("Esc", msg("Close the list"))),
        ],
    },
    Place {
        title: msg("Queued messages"),
        shortcuts: &[
            click(msg("Cmd+click"), msg("Select or deselect one message")),
            click(msg("Shift+click"), msg("Select everything in between")),
            key("Shift+Enter", msg("Save the message being edited")),
        ],
    },
    Place {
        title: msg("Text fields and selected text"),
        shortcuts: &[
            key("Cmd+C, Cmd+X, Cmd+V", msg("Copy, cut, paste")),
            key("Cmd+A", msg("Select all")),
            key("Cmd+Z, Shift+Cmd+Z", msg("Undo, redo")),
        ],
    },
    Place {
        title: msg("Drop-down menus and settings"),
        shortcuts: &[
            key("↑ ↓", msg("Switch to the previous or next choice")),
            key("Space, Enter", msg("Open the menu")),
            key("Enter", msg("Save the field; in the search box, open the first result")),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::bindings::{Bindings, exists};
    use super::{PLACES, title};
    use crate::model::menubar::{Entry, MENUS};

    #[test]
    fn every_action_is_listed_once_and_nothing_else_is() {
        let listed: Vec<_> = PLACES.iter().flat_map(|place| place.shortcuts).filter_map(super::Shortcut::id).collect();
        for id in &listed {
            assert!(exists(id), "{id} is not an action");
            assert_eq!(listed.iter().filter(|one| *one == id).count(), 1, "{id} is listed twice");
        }
        for menu in MENUS.iter().flat_map(|menu| menu.entries) {
            if let Entry::Item(command) = menu
                && let Some(id) = command.id()
            {
                assert!(title(id).is_some(), "{id} is missing from the list");
            }
        }
        let fixed = Bindings::default();
        let rows = PLACES.iter().flat_map(|place| place.shortcuts);
        assert!(rows.filter(|one| one.id().is_none()).all(|one| !one.keys(&fixed).is_empty()));
    }
}
