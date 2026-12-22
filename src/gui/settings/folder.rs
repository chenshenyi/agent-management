//! 設定頁目前改的是全域還是某個資料夾，以及那個層級的 worktree 清單。

use std::path::{Path, PathBuf};

use slint::{ComponentHandle as _, SharedString};

use super::super::Gui;
use super::super::main::view::{list, short};
use super::super::ui::{AppWindow, PageRow, Settings, WorktreeLine};
use crate::actions::config::{self, Folder};
use crate::model::settings::{PAGES, PLUGIN_GROUP, PLUGIN_PAGES};

/// 只在全域看得到的分頁
pub fn is_global(page: &str) -> bool {
    page == PLUGIN_GROUP || PLUGIN_PAGES.contains(&page) || ["roots", "about"].contains(&page)
}

/// 分頁清單；在資料夾模式停在全域分頁時換到第一個
pub fn pages(window: &AppWindow, folder: Option<&Path>) {
    let settings = window.global::<Settings<'_>>();
    let shown: Vec<PageRow> = PAGES
        .iter()
        .filter(|(id, _)| folder.is_none() || !is_global(id))
        .map(|&(id, title)| PageRow {
            id: id.into(),
            title: title.into(),
            header: id == PLUGIN_GROUP,
            child: PLUGIN_PAGES.contains(&id),
        })
        .collect();
    if folder.is_some() && is_global(&settings.get_section()) {
        settings.set_section("run".into());
    }
    settings.set_pages(list(shown));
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
    pages(window, folder.as_deref());
    settings.set_worktrees(list(worktrees(gui, folder.as_deref())));
}

#[cfg(test)]
mod tests {
    use super::is_global;
    use crate::actions::plugins::Kind;
    use crate::model::settings::{PAGES, PLUGIN_GROUP, PLUGIN_PAGES};

    #[test]
    fn every_page_under_plugins_exists_and_is_global_only() {
        let listed = |page: &str| PAGES.iter().any(|(id, _)| *id == page);
        assert!(listed(PLUGIN_GROUP) && is_global(PLUGIN_GROUP));
        for page in PLUGIN_PAGES {
            assert!(listed(page) && is_global(page), "{page}");
        }
        for kind in Kind::ALL {
            assert!(PLUGIN_PAGES.contains(&kind.page()), "{kind:?}");
        }
        assert!(!is_global("run") && !is_global("worktree"));
    }
}
