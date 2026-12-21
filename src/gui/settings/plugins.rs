//! Plugins 分頁：清單照 tag 與搜尋字篩選，打開一個看說明、改 tag。

use std::fs;
use std::iter;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::super::Gui;
use super::super::main::view::list;
use super::super::ui::{AppWindow, GrantRow, PluginRow, Settings};
use super::market;
use crate::actions::executable;
use crate::actions::plugins::{self as installer, Installed};
use crate::model::plugins::Entry;
use crate::model::plugins::all_tags;
use crate::model::plugins::filtered;
use crate::model::plugins::matches;
use crate::model::plugins::parse_tags;
use crate::model::plugins::removable;
use crate::model::plugins::size_text;
use crate::model::settings::{DISABLED, SETTINGS, TAGS_PREFIX, change};
use crate::system::config::Plugins;
use am_core::problem::Problem;
use am_market::external::Extension;
use am_market::sandbox;

/// tag 下拉選單的第一項
const EVERY: &str = "全部 tag";

fn row(entry: &Entry, disabled: &[String]) -> PluginRow {
    PluginRow {
        id: entry.plugin.id.into(),
        title: entry.plugin.title.into(),
        description: entry.plugin.description.into(),
        tags: entry.tags.join("、").into(),
        size: size_text(entry.bytes).into(),
        has_settings: SETTINGS.iter().any(|one| one.plugin == entry.plugin.id),
        removable: removable(entry.plugin.id),
        enabled: !disabled.iter().any(|one| one == entry.plugin.id),
        external: false,
    }
}

fn external_row(gui: &Gui, one: &Installed, plugins: &Plugins) -> PluginRow {
    let manifest = &one.manifest;
    let tags = plugins.tags.get(&manifest.name).unwrap_or(&manifest.tags);
    PluginRow {
        id: manifest.name.as_str().into(),
        title: manifest.title.as_str().into(),
        description: format!("{}（{}）", manifest.description, manifest.level.label()).into(),
        tags: tags.join("、").into(),
        size: size_text(installer::installed_size(&gui.context.borrow(), &manifest.name)).into(),
        has_settings: false,
        removable: true,
        enabled: !plugins.disabled.contains(&manifest.name),
        external: true,
    }
}

/// 照目前的下拉選單與搜尋字重列；市集裝的排在前面
pub fn filter(gui: &Gui, window: &AppWindow) {
    let plugins = gui.context.borrow().config.plugins.clone();
    let settings = window.global::<Settings<'_>>();
    let index = usize::try_from(settings.get_tag_index()).unwrap_or_default();
    let tag = settings.get_tags().row_data(index).filter(|_| index > 0).unwrap_or_default();
    let search = settings.get_search();
    let query = search.trim().to_lowercase();
    let external = installer::installed(&gui.context.borrow());
    let external = external.iter().filter(|one| {
        let manifest = &one.manifest;
        // 主題在自己的分頁
        if manifest.contributes == [Extension::Theme] {
            return false;
        }
        let own = plugins.tags.get(&manifest.name).unwrap_or(&manifest.tags);
        matches(&[&manifest.name, &manifest.title, &manifest.description], own, &tag, &query)
    });
    let builtin = filtered(&plugins.tags, &tag, &search);
    let (optional, core): (Vec<Entry>, Vec<Entry>) = builtin.into_iter().partition(|one| removable(one.plugin.id));
    let rows = external
        .map(|one| external_row(gui, one, &plugins))
        .chain(optional.iter().map(|one| row(one, &plugins.disabled)));
    settings.set_plugins(list(rows.collect()));
    settings.set_core_plugins(list(core.iter().map(|one| row(one, &plugins.disabled)).collect()));
}

/// tag 或裝的東西改了：選單、清單與市集重填，原本選的 tag 還在就繼續選它
pub fn fill(gui: &Gui, window: &AppWindow) {
    let plugins = gui.context.borrow().config.plugins.clone();
    let settings = window.global::<Settings<'_>>();
    let index = usize::try_from(settings.get_tag_index()).unwrap_or_default();
    let chosen = settings.get_tags().row_data(index).unwrap_or_default();
    let mut tags = all_tags(&plugins.tags);
    for one in installer::installed(&gui.context.borrow()) {
        tags.extend(plugins.tags.get(&one.manifest.name).cloned().unwrap_or(one.manifest.tags));
    }
    let all: Vec<SharedString> = iter::once(EVERY.into()).chain(tags.into_iter().map(SharedString::from)).collect();
    let kept = all.iter().position(|one| *one == chosen).unwrap_or_default();
    settings.set_tags(list(all));
    let app = executable().ok().and_then(|path| fs::metadata(path).ok()).map_or(0, |one| one.len());
    settings.set_app_size(size_text(app).into());
    settings.set_tag_index(i32::try_from(kept).unwrap_or_default());
    filter(gui, window);
    market::fill(gui, window);
    let opened = settings.get_plugin().id;
    open(gui, window, &opened);
}

/// 打開一個 plugin 的頁面；空的或不認得的回到清單
pub fn open(gui: &Gui, window: &AppWindow, id: &str) {
    let plugins = gui.context.borrow().config.plugins.clone();
    let settings = window.global::<Settings<'_>>();
    let builtin = filtered(&plugins.tags, "", "").into_iter().find(|one| one.plugin.id == id);
    let found = builtin.map(|one| (row(&one, &plugins.disabled), one.tags)).or_else(|| {
        let one = installer::installed(&gui.context.borrow()).into_iter().find(|one| one.manifest.name == id)?;
        let tags = plugins.tags.get(id).cloned().unwrap_or_else(|| one.manifest.tags.clone());
        Some((external_row(gui, &one, &plugins), tags))
    });
    let (shown, tags) = found.unwrap_or_default();
    let grants = installer::by_name(&gui.context.borrow()).remove(id).map_or_default(|one| {
        let row = |permission: &String| GrantRow {
            id: permission.as_str().into(),
            label: sandbox::describe(permission).unwrap_or_else(|| permission.clone()).into(),
            granted: one.granted.contains(permission),
        };
        one.manifest.permissions.iter().map(row).collect()
    });
    settings.set_grants(list(grants));
    settings.set_plugin_error(gui.addons.error(id).into());
    settings.set_plugin(shown);
    settings.set_plugin_tags(tags.join(", ").into());
}

/// 寫進 `plugins.tags.<id>`（清空是回到預設）。只重填 plugin 的部分，設定列沒儲存的改動不動
pub fn save_tags(gui: &Gui, window: &AppWindow, id: &str, text: &str) {
    let tags = parse_tags(text);
    let outcome = change(&format!("{TAGS_PREFIX}{id}"), (!tags.is_empty()).then_some(tags))
        .map_err(Problem::Refused)
        .and_then(|found| super::write(gui, &[found]));
    let message = outcome.err().map_or_else(|| "已套用 tag".to_owned(), |problem| problem.to_string());
    window.global::<Settings<'_>>().set_message(message.into());
    fill(gui, window);
}

/// 開關一項權限
pub fn set_grant(gui: &Gui, window: &AppWindow, id: &str, permission: &str, on: bool) {
    let outcome = installer::set_grant(&gui.context.borrow(), id, permission, on);
    let message = outcome.err().map_or_else(|| "已更新權限".to_owned(), |problem| problem.to_string());
    window.global::<Settings<'_>>().set_message(message.into());
    open(gui, window, id);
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
    fill(gui, window);
    gui.refresh();
}
