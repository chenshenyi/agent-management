//! 鍵盤與滑鼠的快捷操作一覽：設定的「快捷鍵」頁與命令列的 `shortcuts` 都照這張表。
//! 按鍵寫死在各處的畫面裡，加了或改了要一起改這裡。

use super::{menubar, plugins};
use crate::system::config::Config;
use am_core::locale::{Msg, fixed, msg};

#[derive(Debug, Clone, Copy)]
pub struct Shortcut {
    /// 屬於哪個 plugin；空的一直都在
    plugin: &'static str,
    pub keys: Msg,
    pub action: Msg,
}

/// 在哪裡有效，與那裡的快捷操作
#[derive(Debug, Clone, Copy)]
struct Place {
    title: Msg,
    shortcuts: &'static [Shortcut],
}

const fn key(keys: &'static str, action: Msg) -> Shortcut {
    Shortcut { plugin: "", keys: fixed(keys), action }
}

const fn click(keys: Msg, action: Msg) -> Shortcut {
    Shortcut { plugin: "", keys, action }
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

const PLACES: [Place; 8] = [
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
        title: msg("Text editing"),
        shortcuts: &[
            of("text-edit", key("Cmd+S", msg("Save and keep editing"))),
            of("text-edit", key("Tab", msg("Insert two spaces"))),
            of("text-edit", key(menubar::FIND.label, msg("Find in this file"))),
            of("pipeline", key(menubar::FIND.label, msg("Find in this log"))),
            of("text-edit", key("Cmd+G, Shift+Cmd+G", msg("Go to the next or previous match"))),
            of("text-edit", key("Enter, Shift+Enter", msg("In the find field: go to the next or previous match"))),
            of("text-edit", key("Esc", msg("Close the find field"))),
        ],
    },
    Place {
        title: msg("Web page"),
        shortcuts: &[
            of("webview", key("Cmd+L", msg("Type an address"))),
            of("webview", key("Cmd+R", msg("Reload"))),
            of("webview", key("Cmd+[, Cmd+]", msg("Back, forward"))),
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
    Place {
        title: msg("Anywhere"),
        shortcuts: &[
            key(menubar::SETTINGS.label, msg("Open the settings")),
            key(menubar::CLOSE.label, msg("Close the page, web page or terminal shown, otherwise the window")),
            key(menubar::MINIMIZE.label, msg("Minimize the window")),
            key(menubar::HIDE.label, msg("Hide the app")),
            key(menubar::HIDE_OTHERS.label, msg("Hide the other apps")),
            key(menubar::QUIT.label, msg("Quit")),
            of("jump", key(menubar::JUMP_PLACES.label, msg("Go to a folder, repo, worktree or session"))),
            of("jump", key(menubar::JUMP_FILES.label, msg("Go to a file in the selected folder"))),
            of("chats", key(menubar::JUMP_CHATS.label, msg("Search what was said in all conversations"))),
            of(
                "pick",
                key(
                    "Cmd+Option+D",
                    msg("Turn the debugging picker on or off: click anything and type the change you want"),
                ),
            ),
            of("pick", key("Esc", msg("Leave the debugging picker"))),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::PLACES;
    use crate::model::menubar::{Entry, MENUS};

    #[test]
    fn every_shortcut_of_the_menu_bar_is_listed() {
        let listed: Vec<_> =
            PLACES.iter().flat_map(|place| place.shortcuts).flat_map(|one| one.keys.source().split(", ")).collect();
        let entries = MENUS.iter().flat_map(|menu| menu.entries);
        for entry in entries {
            if let Entry::Item(command) = entry
                && let Some(key) = command.key()
            {
                assert!(listed.contains(&key.label), "{} is missing from the list", key.label);
            }
        }
    }
}
