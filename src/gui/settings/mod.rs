//! 設定頁：分頁、匯入的資料夾與 worktree 位置；列在 `rows`，Plugins 分頁在 `plugins`。儲存走跟命令列 `config` 相同的寫入。

mod market;
mod plugins;
mod rows;

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::Gui;
use super::main::external;
use super::main::view::{list, short};
use super::ui::{AppWindow, LocationRow, PageRow, RootRow, Settings};
use crate::actions::worktree;
use crate::model::settings::PAGES;
use crate::system::config::{Change, Config, apply};
use crate::system::problem::{Outcome, Problem};

const PAGE_SETTINGS: i32 = 1;

/// 匯入的資料夾與各 repo 的 worktree 位置；這兩區改了馬上生效
fn fill_workspace(gui: &Gui, window: &AppWindow) -> Outcome {
    let context = gui.context.borrow();
    let settings = window.global::<Settings<'_>>();
    let workspace = context.workspace.load()?;
    let roots = workspace
        .roots
        .iter()
        .map(|path| RootRow { path: path.display().to_string().into(), label: short(&context, path) })
        .collect();
    settings.set_roots(list(roots));
    let focus = settings.get_focus();
    let repositories: Vec<PathBuf> = if focus.is_empty() {
        workspace.worktree_directories.keys().cloned().collect()
    } else {
        vec![PathBuf::from(focus.as_str())]
    };
    let locations = repositories
        .iter()
        .map(|repository| LocationRow {
            repository: repository.display().to_string().into(),
            label: short(&context, repository),
            directory: workspace
                .worktree_directories
                .get(repository)
                .map_or_default(|path| path.display().to_string())
                .into(),
            default_directory: short(&context, &context.local.worktree_directory(repository)),
        })
        .collect();
    settings.set_locations(list(locations));
    Ok(())
}

/// 從設定檔重填整頁，沒存的改動丟掉
pub fn fill(gui: &Gui, window: &AppWindow) -> Outcome {
    let settings = window.global::<Settings<'_>>();
    {
        let context = gui.context.borrow();
        let config = Config::load(&context.local.config_file())?;
        let home = &context.local.home;
        settings.set_rows(rows::all(&config, home));
        let pages = PAGES.map(|(id, title)| PageRow { id: id.into(), title: title.into() });
        settings.set_pages(list(pages.to_vec()));
    }
    plugins::fill(gui, window);
    fill_workspace(gui, window)
}

/// 打開設定頁。`section` 是分頁（不給維持上次的）；帶 `repository` 停在它的 worktree 位置，
/// 帶 `plugin` 停在那個 plugin 的頁面
pub fn show(gui: &Gui, repository: Option<&Path>, section: Option<&str>, plugin: Option<&str>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let settings = window.global::<Settings<'_>>();
    settings.set_focus(repository.map_or_default(|path| path.display().to_string()).into());
    settings.set_message(SharedString::new());
    let wanted = repository.map(|_| "worktree").or_else(|| plugin.map(|_| "plugins")).or(section);
    if let Some(wanted) = wanted {
        settings.set_section(wanted.into());
    }
    let current = settings.get_section();
    let title = PAGES.iter().find(|(id, _)| *id == current.as_str()).map_or("", |(_, title)| title);
    settings.set_section_title(title.into());
    let opened = window.get_page() == PAGE_SETTINGS;
    window.set_page(PAGE_SETTINGS);
    // 已經在設定頁時不重填整頁，沒儲存的改動才不會掉
    let outcome = if opened { fill_workspace(gui, &window) } else { fill(gui, &window) };
    if let Err(problem) = outcome {
        settings.set_message(problem.to_string().into());
    }
    plugins::open(gui, &window, plugin.unwrap_or_default());
}

/// 離開設定頁，回到主畫面
pub fn leave(window: &AppWindow) {
    window.set_page(0);
}

/// 「關閉」：沒有改動直接離開，有的話先問要不要放棄
fn close(gui: &Gui, window: &AppWindow) {
    if rows::changes(window).is_ok_and(|found| found.is_empty()) {
        leave(window);
    } else {
        super::dialogs::ask_confirm(
            gui,
            window,
            ["放棄改動", "這一頁有還沒儲存的改動，要放棄嗎？", "", "放棄"],
            super::dialogs::Confirm::DiscardSettings,
        );
    }
}

/// 設定檔在別處改過：這頁沒有改動就重填，有的話只提醒
pub fn follow(gui: &Gui, window: &AppWindow) {
    let settings = window.global::<Settings<'_>>();
    if window.get_page() != PAGE_SETTINGS {
        return;
    }
    if rows::changes(window).is_ok_and(|found| found.is_empty()) {
        finish(gui, window, Ok(()), "");
    } else {
        settings.set_message("設定檔在別處改過；儲存只會寫你在這一頁改的項目".into());
    }
}

fn write(gui: &Gui, changes: &[Change]) -> Outcome {
    {
        let mut context = gui.context.borrow_mut();
        let file = context.local.config_file();
        apply(&file, changes)?;
        context.config = Config::load(&file)?;
    }
    // 自己寫的：記下修改時間，免得被當成別處改過、把結果訊息清掉
    gui.seen.set(external::stamps(gui));
    gui.fill_form();
    Ok(())
}

/// 做完重填並顯示結果
fn finish(gui: &Gui, window: &AppWindow, outcome: Outcome, done: &str) {
    let settings = window.global::<Settings<'_>>();
    match outcome.and_then(|()| fill(gui, window)) {
        Ok(()) => settings.set_message(done.into()),
        Err(problem) => settings.set_message(problem.to_string().into()),
    }
}

fn save(gui: &Gui, window: &AppWindow) {
    let outcome = rows::changes(window).map_err(Problem::Refused).and_then(|found| write(gui, &found));
    finish(gui, window, outcome, "已儲存");
}

fn save_location(gui: &Gui, window: &AppWindow, repository: &str, directory: &str) {
    let directory = (!directory.trim().is_empty()).then(|| Path::new(directory.trim()));
    let outcome = worktree::set_location(&gui.context.borrow(), Path::new(repository), directory)
        .and_then(|()| fill_workspace(gui, window));
    let message = outcome.err().map_or_else(|| "已套用".to_owned(), |problem| problem.to_string());
    window.global::<Settings<'_>>().set_message(message.into());
}

fn pick_location(window: &AppWindow, index: i32) {
    let Some(path) = rfd::FileDialog::new().pick_folder() else {
        return;
    };
    let locations = window.global::<Settings<'_>>().get_locations();
    let index = usize::try_from(index).unwrap_or_default();
    if let Some(mut row) = locations.row_data(index) {
        row.directory = path.display().to_string().into();
        locations.set_row_data(index, row);
    }
}

fn change_roots(gui: &Gui, window: &AppWindow, outcome: Outcome) {
    let message = outcome.and_then(|()| fill_workspace(gui, window)).err().map_or_default(|one| one.to_string());
    window.global::<Settings<'_>>().set_message(message.into());
    gui.rescan();
}

pub fn install_confirmed(gui: &Gui) {
    market::install(gui);
}

/// 市集操作或安裝做完：重讀設定（安裝可能停用了內建功能），套到整個視窗
pub fn market_changed(gui: &Gui, outcome: Result<String, String>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    // 寫一次空的改動：重讀設定檔並套用
    let reloaded = write(gui, &[]).map_err(|one| one.to_string());
    let message = outcome.and_then(|done| reloaded.map(|()| done)).unwrap_or_else(|problem| problem);
    let settings = window.global::<Settings<'_>>();
    settings.set_market_busy(false);
    settings.set_message(message.as_str().into());
    plugins::fill(gui, &window);
    // 已經離開設定頁的話，在主畫面告訴使用者
    if window.get_page() != PAGE_SETTINGS {
        gui.say(&message);
    }
    gui.refresh();
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    market::bind(window, gui);
    macro_rules! on {
        ($owner:expr, $event:ident, |$target:ident, $shown:ident $(, $argument:ident)*| $body:expr) => {{
            let $target = Rc::clone(gui);
            $owner.$event(move |$($argument),*| {
                if let Some($shown) = $target.window.upgrade() {
                    $body;
                }
            });
        }};
    }
    let settings = window.global::<Settings<'_>>();
    on!(window, on_settings, |target, _shown| show(&target, None, None, None));
    on!(window, on_location_settings, |target, _shown| {
        if let Ok(repository) = super::main::events::selected_directory(&target) {
            show(&target, Some(&repository), None, None);
        }
    });
    on!(settings, on_save, |target, shown| save(&target, &shown));
    on!(settings, on_close, |target, shown| close(&target, &shown));
    on!(settings, on_reload, |target, shown| finish(&target, &shown, Ok(()), ""));
    on!(settings, on_show_all, |target, _shown| show(&target, None, Some("worktree"), None));
    on!(settings, on_show_section, |target, _shown, section| show(&target, None, Some(&section), None));
    on!(settings, on_filter_plugins, |target, shown| {
        plugins::filter(&target, &shown);
    });
    on!(settings, on_open_plugin, |target, shown, id| {
        plugins::open(&target, &shown, &id);
    });
    on!(settings, on_set_plugin_enabled, |target, shown, id, enabled| {
        plugins::set_enabled(&target, &shown, &id, enabled);
    });
    on!(settings, on_save_tags, |target, shown, id, text| plugins::save_tags(&target, &shown, &id, &text));
    on!(settings, on_reset, |_target, shown, key| rows::reset(&shown, &key));
    on!(settings, on_pick_app, |_target, shown, key| rows::pick_app(&shown, &key));
    on!(settings, on_save_location, |target, shown, repository, directory| {
        save_location(&target, &shown, &repository, &directory);
    });
    on!(settings, on_pick_location, |_target, shown, index| pick_location(&shown, index));
    on!(settings, on_add_root, |target, shown| {
        if let Some(path) = rfd::FileDialog::new().pick_folder() {
            let outcome = worktree::add_root(&target.context.borrow(), &path);
            change_roots(&target, &shown, outcome);
        }
    });
    on!(settings, on_remove_root, |target, shown, path| {
        let outcome = worktree::remove_root(&target.context.borrow(), Path::new(path.as_str()));
        change_roots(&target, &shown, outcome);
    });
}
