//! 設定頁目前改的是全域還是某個資料夾，以及那個層級的 worktree 清單。

use std::path::{Path, PathBuf};

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::super::Gui;
use super::super::main::view::{list, short, sync};
use super::super::ui::{AppWindow, PageRow, PartRow, Settings, ShortcutGroup, ShortcutRow, WorktreeLine};
use super::search;
use crate::actions::config::{self, Folder};
use crate::model::plugins::page_used;
use crate::model::settings::{GROUPS, PARTS, Part, holds, is_global};
use crate::model::shortcuts::bindings::Bindings;
use crate::model::shortcuts::{Shortcut, places};
use crate::system::config::Config;
use am_core::locale::Msg;

/// 群組換成底下第一個看得到的分頁；`folder` 是在改某個資料夾的設定
pub fn landing(page: &str, folder: bool) -> &str {
    let group = GROUPS.iter().find(|group| group.id == page);
    let first = group.and_then(|group| group.pages.iter().find(|(id, _)| !folder || !is_global(id)));
    first.map_or(page, |(id, _)| id)
}

/// 右側欄的清單：群組標題，與 `current` 所在那一組底下的分頁（其他組收著）。
/// 不列整頁都屬於移除掉的 plugin 的；`folder` 時沒有只在全域的
fn listed(config: &Config, folder: bool, current: &str) -> Vec<PageRow> {
    let row = |id: &str, title: &str, header: bool, open: bool, child: bool| PageRow {
        id: id.into(),
        title: title.into(),
        header,
        open,
        child,
    };
    let mut rows = Vec::new();
    for group in GROUPS.iter().filter(|group| !folder || !is_global(group.id)) {
        let open = holds(group, current);
        let inside = group.pages.iter().filter(|(id, _)| (!folder || !is_global(id)) && page_used(config, id));
        let mut inside = inside.map(|(id, title)| row(id, title.tr(), false, false, true)).peekable();
        // 底下的分頁都不在了，標題也不列
        if group.pages.is_empty() || inside.peek().is_some() {
            rows.push(row(group.id, group.title.tr(), !group.pages.is_empty(), open, false));
        }
        if open {
            rows.extend(inside);
        }
    }
    rows
}

/// `rows` 是另一份清單，逐列比
fn same(one: &ShortcutGroup, other: &ShortcutGroup) -> bool {
    one.title == other.title && one.rows.iter().eq(other.rows.iter())
}

/// 「快捷鍵」頁的內容
fn shortcuts(config: &Config) -> Vec<ShortcutGroup> {
    let bindings = Bindings::of(&config.shortcuts);
    let row = |one: &Shortcut| ShortcutRow {
        id: one.id().unwrap_or_default().into(),
        keys: one.keys(&bindings).into(),
        action: one.action.tr().into(),
        changed: one.id().is_some_and(|id| config.shortcuts.contains_key(id)),
    };
    let found = places(config).into_iter();
    found
        .map(|(title, shortcuts)| ShortcutGroup {
            title: title.tr().into(),
            rows: list(shortcuts.into_iter().map(row).collect()),
        })
        .collect()
}

/// 分頁清單；在資料夾模式停在全域分頁，或那一頁的功能被移除時換到第一個
pub fn pages(window: &AppWindow, config: &Config, folder: Option<&Path>) {
    let settings = window.global::<Settings<'_>>();
    let section = settings.get_section();
    if folder.is_some() && is_global(&section) || !page_used(config, &section) {
        settings.set_section("run".into());
    }
    settings.set_pages(list(listed(config, folder.is_some(), &settings.get_section())));
    let groups = shortcuts(config);
    // 一樣就不換，捲到一半才不會跳
    sync(&settings.get_shortcuts(), groups, same, |model| settings.set_shortcuts(model));
    settings.set_shortcuts_changed(!config.shortcuts.is_empty());
    settings.set_parts(list(parts()));
}

/// 每一頁分成哪些小節
pub fn parts() -> Vec<PartRow> {
    let row =
        |one: Part| PartRow { id: one.id.into(), page: one.page.into(), title: one.title.map_or("", Msg::tr).into() };
    PARTS.map(row).into()
}

/// 這個層級的 worktree：資料夾底下全部 repo 的，全域是全部
fn worktrees(gui: &Gui, folder: Option<&Path>) -> Vec<WorktreeLine> {
    let context = gui.context.borrow();
    let snapshot = gui.snapshot.borrow();
    snapshot
        .worktrees
        .iter()
        .filter(|(repository, _)| folder.is_none_or(|one| repository.starts_with(one)))
        .flat_map(|(repository, all)| all.iter().filter(move |one| one.path != *repository))
        .map(|one| WorktreeLine {
            path: one.path.display().to_string().into(),
            label: short(&context, &one.path),
            branch: one.branch.as_str().into(),
        })
        .collect()
}

/// 層級換了或資料夾設定檔改了：標題、信任提示、worktree 清單
pub fn fill(gui: &Gui, window: &AppWindow) {
    let folder: Option<PathBuf> = gui.settings_target.borrow().clone();
    let settings = window.global::<Settings<'_>>();
    let untrusted = match folder.as_deref().map(|one| config::folder(&gui.context.borrow(), one)) {
        Some(Folder::Untrusted(content)) => content,
        Some(Folder::Missing | Folder::Trusted(_)) | None => String::new(),
    };
    settings.set_untrusted(untrusted.into());
    settings.set_folder(folder.as_ref().map_or_default(|one| one.display().to_string()).into());
    let name = folder.as_deref().and_then(Path::file_name);
    settings.set_folder_label(name.map_or_else(SharedString::new, |one| one.to_string_lossy().as_ref().into()));
    pages(window, &gui.context.borrow().config, folder.as_deref());
    search::fill(gui, window);
    settings.set_worktrees(list(worktrees(gui, folder.as_deref())));
}

#[cfg(test)]
mod tests {
    use super::{landing, listed};
    use crate::actions::plugins::Kind;
    use crate::model::settings::{GROUPS, PLUGIN_GROUP, SETTINGS, holds, is_global, page_ids};
    use crate::system::config::Config;

    fn ids(folder: bool, current: &str) -> Vec<String> {
        listed(&Config::default(), folder, current).iter().map(|row| row.id.to_string()).collect()
    }

    #[test]
    fn every_setting_and_plugin_kind_has_a_page() {
        for setting in SETTINGS {
            assert!(page_ids().any(|id| id == setting.section.page()), "{}", setting.key);
        }
        for kind in Kind::ALL {
            assert!(page_ids().any(|id| id == kind.page()) && is_global(kind.page()), "{kind:?}");
        }
    }

    #[test]
    fn a_folder_only_lists_groups_with_something_of_its_own() {
        assert_eq!(ids(true, "run"), ["agent", "run", "commit", "opening", "workspaces"]);
        assert_eq!(ids(true, "worktree"), ["agent", "opening", "workspaces", "worktree"]);
    }

    #[test]
    fn only_the_group_of_the_current_page_is_open() {
        for current in page_ids().filter(|id| landing(id, false) == *id) {
            let inside = GROUPS.iter().find(|group| holds(group, current)).map_or(&[][..], |group| group.pages);
            let found = ids(false, current);
            assert_eq!(found.len(), GROUPS.len() + inside.len(), "{current}: {found:?}");
            assert!(found.iter().any(|id| id == current), "{current}: {found:?}");
        }
    }

    #[test]
    fn a_group_opens_its_first_visible_page() {
        let cases = [
            ("agent", false, "run"),
            ("workspaces", false, "roots"),
            ("workspaces", true, "worktree"),
            (PLUGIN_GROUP, false, "core"),
            ("about", false, "about"),
            ("commit", true, "commit"),
        ];
        for (page, folder, expected) in cases {
            assert_eq!(landing(page, folder), expected, "{page} folder={folder}");
        }
    }
}
