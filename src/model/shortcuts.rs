//! 鍵盤與滑鼠的快捷操作一覽：設定的「快捷鍵」頁與命令列的 `shortcuts` 都照這張表。
//! 按鍵寫死在各處的畫面裡，加了或改了要一起改這裡。

use am_core::locale::{Msg, fixed, msg};

#[derive(Debug, Clone, Copy)]
pub struct Shortcut {
    pub keys: Msg,
    pub action: Msg,
}

/// 在哪裡有效，與那裡的快捷操作
#[derive(Debug, Clone, Copy)]
pub struct Place {
    pub title: Msg,
    pub shortcuts: &'static [Shortcut],
}

const fn key(keys: &'static str, action: Msg) -> Shortcut {
    Shortcut { keys: fixed(keys), action }
}

const fn click(keys: Msg, action: Msg) -> Shortcut {
    Shortcut { keys, action }
}

pub const PLACES: [Place; 7] = [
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
            key("↑ ↓", msg("Choose from the list")),
            key("Enter, Tab", msg("Insert the chosen one")),
            key("Esc", msg("Close the list")),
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
        title: msg("Web page"),
        shortcuts: &[
            key("Cmd+L", msg("Type an address")),
            key("Cmd+R", msg("Reload")),
            key("Cmd+[, Cmd+]", msg("Back, forward")),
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
            key("Cmd+K", msg("Go to a folder, repo, worktree or session")),
            key("Cmd+P", msg("Go to a file in the selected folder")),
            key("Shift+Cmd+F", msg("Search what was said in all conversations")),
            key(
                "Cmd+Option+D",
                msg("Turn the debugging picker on or off: click anything and type the change you want"),
            ),
            key("Esc", msg("Leave the debugging picker")),
        ],
    },
];
