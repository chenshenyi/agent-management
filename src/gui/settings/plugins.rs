//! Plugins 分頁：清單照 tag 與搜尋字篩選，打開一個看說明、改 tag。

use std::iter;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::super::Gui;
use super::super::main::view::list;
use super::super::ui::{AppWindow, PluginRow, Settings};
use crate::model::plugins::{Entry, all_tags, filtered, parse_tags, removable};
use crate::model::settings::{DISABLED, SETTINGS, TAGS_PREFIX, change};
use crate::system::config::Plugins;
use crate::system::problem::Problem;

/// tag 下拉選單的第一項
const EVERY: &str = "全部 tag";

fn row(entry: &Entry, disabled: &[String]) -> PluginRow {
    PluginRow {
        id: entry.plugin.id.into(),
        title: entry.plugin.title.into(),
        description: entry.plugin.description.into(),
        tags: entry.tags.join("、").into(),
        lines: i32::try_from(entry.lines).unwrap_or(i32::MAX),
        has_settings: SETTINGS.iter().any(|one| one.plugin == entry.plugin.id),
        removable: removable(entry.plugin.id),
        enabled: !disabled.iter().any(|one| one == entry.plugin.id),
    }
}

/// 照目前的下拉選單與搜尋字重列
pub fn filter(window: &AppWindow, plugins: &Plugins) {
    let settings = window.global::<Settings<'_>>();
    let index = usize::try_from(settings.get_tag_index()).unwrap_or_default();
    let tag = settings.get_tags().row_data(index).filter(|_| index > 0).unwrap_or_default();
    let found = filtered(&plugins.tags, &tag, &settings.get_search());
    settings.set_plugins(list(found.iter().map(|one| row(one, &plugins.disabled)).collect()));
}

/// tag 改了：選單與清單重填，原本選的 tag 還在就繼續選它
pub fn fill(window: &AppWindow, plugins: &Plugins) {
    let settings = window.global::<Settings<'_>>();
    let index = usize::try_from(settings.get_tag_index()).unwrap_or_default();
    let chosen = settings.get_tags().row_data(index).unwrap_or_default();
    let all: Vec<SharedString> =
        iter::once(EVERY.into()).chain(all_tags(&plugins.tags).into_iter().map(SharedString::from)).collect();
    let kept = all.iter().position(|one| *one == chosen).unwrap_or_default();
    settings.set_tags(list(all));
    settings.set_tag_index(i32::try_from(kept).unwrap_or_default());
    filter(window, plugins);
    let opened = settings.get_plugin().id;
    open(window, plugins, &opened);
}

/// 打開一個 plugin 的頁面；空的或不認得的回到清單
pub fn open(window: &AppWindow, plugins: &Plugins, id: &str) {
    let settings = window.global::<Settings<'_>>();
    let found = filtered(&plugins.tags, "", "").into_iter().find(|one| one.plugin.id == id);
    settings.set_plugin_tags(found.as_ref().map_or_default(|one| one.tags.join(", ")).into());
    settings.set_plugin(found.as_ref().map_or_else(PluginRow::default, |one| row(one, &plugins.disabled)));
}

/// 寫進 `plugins.tags.<id>`（清空是回到預設）。只重填 plugin 的部分，設定列沒儲存的改動不動
pub fn save_tags(gui: &Gui, window: &AppWindow, id: &str, text: &str) {
    let tags = parse_tags(text);
    let outcome = change(&format!("{TAGS_PREFIX}{id}"), (!tags.is_empty()).then_some(tags))
        .map_err(Problem::Refused)
        .and_then(|found| super::write(gui, &[found]));
    let message = outcome.err().map_or_else(|| "已套用 tag".to_owned(), |problem| problem.to_string());
    window.global::<Settings<'_>>().set_message(message.into());
    refill(gui, window);
}

fn refill(gui: &Gui, window: &AppWindow) {
    let plugins = gui.context.borrow().config.plugins.clone();
    fill(window, &plugins);
}

/// 移除或加回一個 plugin；馬上套到整個視窗
pub fn set_enabled(gui: &Gui, window: &AppWindow, id: &str, enabled: bool) {
    let mut disabled = gui.context.borrow().config.plugins.disabled.clone();
    disabled.retain(|one| one != id);
    if !enabled {
        disabled.push(id.to_owned());
    }
    let outcome = change(DISABLED, (!disabled.is_empty()).then_some(disabled))
        .map_err(Problem::Refused)
        .and_then(|found| super::write(gui, &[found]));
    let done = if enabled { "已加回" } else { "已移除" };
    let message = outcome.err().map_or_else(|| done.to_owned(), |problem| problem.to_string());
    window.global::<Settings<'_>>().set_message(message.into());
    refill(gui, window);
    gui.refresh();
}
