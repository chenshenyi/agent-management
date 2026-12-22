//! Plugins 分頁：清單照 tag 與搜尋字篩選，打開一個看說明、改 tag。

use std::collections::BTreeSet;
use std::iter;
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::super::Gui;
use super::super::main::view::list;
use super::super::ui::{AppWindow, GrantRow, OfferRow, PluginRow, Settings};
use super::{market, themes};
use crate::actions::plugins::{self as installer, Installed, Kind};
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
        spec: SharedString::new(),
        picked: false,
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
        spec: format!("{}@{}", manifest.name, one.marketplace).into(),
        picked: false,
    }
}

/// 內建的被移除了
fn gone(entry: &Entry, plugins: &Plugins) -> bool {
    removable(entry.plugin.id) && plugins.disabled.iter().any(|one| one == entry.plugin.id)
}

/// 這個分頁移除掉的內建 plugin：跟市集裡還沒裝的列在一起，裝回來就是加回
pub fn removed(plugins: &Plugins, page: &str) -> Vec<OfferRow> {
    let mut found = filtered(&plugins.tags, "", "");
    found.retain(|one| page == Kind::of_builtin(one.plugin.id).page() && gone(one, plugins));
    let row = |one: Entry| OfferRow {
        spec: one.plugin.title.into(),
        name: one.plugin.id.into(),
        description: one.plugin.description.into(),
        installed: false,
        builtin: true,
    };
    found.into_iter().map(row).collect()
}

/// 照目前的分頁、下拉選單與搜尋字重列；市集裝的排在前面
pub fn filter(gui: &Gui, window: &AppWindow) {
    let plugins = gui.context.borrow().config.plugins.clone();
    let settings = window.global::<Settings<'_>>();
    let index = usize::try_from(settings.get_tag_index()).unwrap_or_default();
    let tag = settings.get_tags().row_data(index).filter(|_| index > 0).unwrap_or_default();
    let search = settings.get_search();
    let page = settings.get_section();
    let query = search.trim().to_lowercase();
    let external = installer::installed(&gui.context.borrow());
    let external = external.iter().filter(|one| {
        let manifest = &one.manifest;
        // 主題頁有自己的清單，這裡只補上它沒列的：停用中的
        let kind = Kind::of(&manifest.contributes);
        let listed = kind == Kind::Theme && !plugins.disabled.contains(&manifest.name);
        if listed || kind.page() != page.as_str() {
            return false;
        }
        let own = plugins.tags.get(&manifest.name).unwrap_or(&manifest.tags);
        matches(&[&manifest.name, &manifest.title, &manifest.description], own, &tag, &query)
    });
    let mut builtin = filtered(&plugins.tags, &tag, &search);
    // 移除掉的不列在這裡，列在下面的「可安裝」（`removed`）
    builtin.retain(|one| page.as_str() == Kind::of_builtin(one.plugin.id).page() && !gone(one, &plugins));
    let (optional, core): (Vec<Entry>, Vec<Entry>) = builtin.into_iter().partition(|one| removable(one.plugin.id));
    // 重列之後勾選留著；篩掉看不見的不算，才不會移除到沒看到的
    let picked = picked(&settings);
    let rows: Vec<PluginRow> = external
        .map(|one| external_row(gui, one, &plugins))
        .chain(optional.iter().map(|one| row(one, &plugins.disabled)))
        .map(|one| PluginRow { picked: picked.contains(one.id.as_str()), ..one })
        .collect();
    let count = rows.iter().filter(|one| one.picked).count();
    settings.set_picked_count(i32::try_from(count).unwrap_or(i32::MAX));
    settings.set_plugins(list(rows));
    settings.set_core_plugins(list(core.iter().map(|one| row(one, &plugins.disabled)).collect()));
}

/// 清單上勾著的 plugin
pub fn picked(settings: &Settings<'_>) -> BTreeSet<String> {
    settings.get_plugins().iter().filter(|one| one.picked).map(|one| one.id.to_string()).collect()
}

/// 勾或取消清單上的一列；`id` 是 `None` 代表全部
pub fn pick(window: &AppWindow, id: Option<&str>, on: bool) {
    let settings = window.global::<Settings<'_>>();
    let rows = settings.get_plugins();
    for index in 0..rows.row_count() {
        if let Some(mut one) = rows.row_data(index)
            && id.is_none_or(|id| one.id == id)
        {
            one.picked = on;
            rows.set_row_data(index, one);
        }
    }
    settings.set_picked_count(i32::try_from(picked(&settings).len()).unwrap_or(i32::MAX));
}

/// 移除或加回勾著的全部；做完清掉勾選
pub fn set_picked_enabled(gui: &Gui, window: &AppWindow, enabled: bool) {
    let ids: Vec<String> = picked(&window.global::<Settings<'_>>()).into_iter().collect();
    pick(window, None, false);
    set_enabled(gui, window, &ids, enabled);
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

/// 移除或加回幾個 plugin；馬上套到整個視窗
pub fn set_enabled(gui: &Gui, window: &AppWindow, ids: &[String], enabled: bool) {
    let mut disabled = gui.context.borrow().config.plugins.disabled.clone();
    disabled.retain(|one| !ids.contains(one));
    if !enabled {
        disabled.extend_from_slice(ids);
    }
    let outcome = change(DISABLED, (!disabled.is_empty()).then_some(disabled))
        .map_err(Problem::Refused)
        .and_then(|found| super::write(gui, &[found]));
    // 市集裝的是停用（檔案還在），內建的叫移除
    let external = installer::by_name(&gui.context.borrow());
    let done = match (ids.iter().all(|id| external.contains_key(id)), enabled) {
        (true, true) => "已啟用",
        (true, false) => "已停用",
        (false, true) => "已安裝",
        (false, false) => "已移除",
    };
    let message = outcome.err().map_or_else(|| done.to_owned(), |problem| problem.to_string());
    window.global::<Settings<'_>>().set_message(message.into());
    // 移除了正打開的內建 plugin：它不在清單上了，回到清單
    let settings = window.global::<Settings<'_>>();
    let opened = settings.get_plugin().id;
    if !enabled && ids.iter().any(|id| opened == id.as_str() && !external.contains_key(id)) {
        settings.set_plugin(PluginRow::default());
    }
    fill(gui, window);
    themes::fill(gui, window);
    gui.refresh();
}

/// 清單上的勾選與批量移除、加回
pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let settings = window.global::<Settings<'_>>();
    let weak = window.as_weak();
    settings.on_pick(move |id, on| {
        if let Some(shown) = weak.upgrade() {
            pick(&shown, Some(&id), on);
        }
    });
    let all = window.as_weak();
    settings.on_pick_all(move |on| {
        if let Some(shown) = all.upgrade() {
            pick(&shown, None, on);
        }
    });
    let target = Rc::clone(gui);
    settings.on_set_picked_enabled(move |enabled| {
        if let Some(shown) = target.window.upgrade() {
            set_picked_enabled(&target, &shown, enabled);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::removed;
    use crate::system::config::Plugins;

    #[test]
    fn removed_builtins_are_offered_on_their_own_page() {
        let disabled = ["todo", "gitlab", "agent", "lang-c"].map(str::to_owned).to_vec();
        let plugins = Plugins { disabled, ..Plugins::default() };
        let names = |page: &str| -> Vec<String> {
            removed(&plugins, page).into_iter().map(|one| one.name.to_string()).collect()
        };
        // 不能移除的（agent）與市集裝的（lang-c）都不算
        assert_eq!(names("core"), ["todo"]);
        assert_eq!(names("hosting"), ["gitlab"]);
        assert_eq!(names("highlight"), Vec::<String>::new());
    }
}
