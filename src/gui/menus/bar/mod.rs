//! 螢幕頂端的選單列：照 `model::menubar` 列出項目、決定能不能按，按了呼叫跟視窗按鈕同一個函式。
//! 選單列的項目固定，現在不能用的變灰（右鍵選單則是不列）；移除掉的 plugin 的項目不列。

mod native;
mod run;
mod status;
#[cfg(test)]
mod tests;

pub use native::{install, refresh};

use super::super::{Gui, addons, keys};
use crate::model::menubar::{Command, Entry, MENUS, Role};
use crate::model::shortcuts::key::Key;

/// 一個項目按下去做什麼
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Command(Command),
    /// 切到右側欄的某個分頁
    Tab(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Row {
    Item { action: Action, title: String, key: Option<Key> },
    Separator,
    Services,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Column {
    title: String,
    role: Role,
    rows: Vec<Row>,
}

/// 現在的選單列。沒東西的分隔線不留
fn describe(gui: &Gui) -> Vec<Column> {
    let columns = MENUS.iter().map(|menu| {
        let mut rows = Vec::new();
        for entry in menu.entries {
            match *entry {
                Entry::Item(command) => {
                    let plugin = command.plugin();
                    if plugin.is_empty() || gui.enabled(plugin) {
                        let title = command.title().tr().to_owned();
                        rows.push(Row::Item { action: Action::Command(command), title, key: keys::shown(command) });
                    }
                }
                Entry::Tabs => rows.extend(addons::tab::every(gui).into_iter().map(|(name, title)| Row::Item {
                    action: Action::Tab(name),
                    title,
                    key: None,
                })),
                Entry::Separator if rows.last().is_none_or(|last| *last == Row::Separator) => {}
                Entry::Separator => rows.push(Row::Separator),
                Entry::Services => rows.push(Row::Services),
            }
        }
        if rows.last() == Some(&Row::Separator) {
            rows.pop();
        }
        Column { title: menu.title.tr().to_owned(), role: menu.role, rows }
    });
    columns.collect()
}
