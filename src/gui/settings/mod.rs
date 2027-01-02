//! 設定頁：分頁、匯入的資料夾；列在 `rows`，目前的層級在 `folder`，Plugins 分頁在 `plugins`。改了就存，走跟命令列 `config` 相同的寫入。

pub mod claude;
pub mod folder;
mod layers;
mod locales;
mod market;
mod plugins;
mod rows;
pub mod scan;
mod search;
mod sections;
mod themes;

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::main::events::DIRECTORY_PREFIX;
use super::main::view::{list, short, sync};
use super::main::{cards, external};
use super::ui::{About, AppWindow, FileApps, RootRow, Scan, SettingRow, Settings};
use super::{Gui, addons, restart};
use crate::actions::plugins::Kind;
use crate::actions::{config, worktree};
use crate::model::settings::{GROUPS, PLUGIN_GROUP, SHORTCUTS, is_global};
use crate::system::config::{Change, Config};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

pub const PAGE_SETTINGS: i32 = 1;
/// 平常收著的那一節（`model::settings::PARTS` 的代號）
const ADVANCED: &str = "advanced";

/// 匯入的資料夾；改了馬上生效
fn fill_workspace(gui: &Gui, window: &AppWindow) -> Outcome {
    let context = gui.context.borrow();
    let roots = context
        .workspace
        .load()?
        .roots
        .iter()
        .map(|path| RootRow { path: path.display().to_string().into(), label: short(&context, path) })
        .collect();
    window.global::<Settings<'_>>().set_roots(list(roots));
    Ok(())
}

/// 目前層級的設定列
fn fill_rows(gui: &Gui, window: &AppWindow) -> Outcome {
    let folder = gui.settings_target.borrow().clone();
    let context = gui.context.borrow();
    let found = config::resolved(&context, folder.as_deref())?;
    let settings = window.global::<Settings<'_>>();
    // 改在原本的列上：剛點進去的欄位才不會因為上一欄存檔而失去焦點
    let all = rows::all(&found, folder.as_deref(), &context.local.home);
    let changed = all.iter().filter(|row| row.part == ADVANCED && !row.is_default).count();
    settings.set_advanced_changed(i32::try_from(changed).unwrap_or_default());
    sync(&settings.get_rows(), all, PartialEq::eq, |rows| settings.set_rows(rows));
    sections::apps::fill(window, &found, folder.as_deref());
    settings.set_unknown(config::unknown_lines(&context, &found).join("\n").into());
    if !found.problems.is_empty() {
        settings.set_message(found.problems.join("\n").into());
    }
    Ok(())
}

/// 從設定檔重填整頁，沒存的改動丟掉
pub fn fill(gui: &Gui, window: &AppWindow) -> Outcome {
    fill_rows(gui, window)?;
    layers::fill(gui, window)?;
    folder::fill(gui, window);
    sections::about::fill(gui, window);
    refill_installed(gui, window);
    scan::fill(gui, window);
    claude::fill(gui, window);
    restart::show(gui);
    fill_workspace(gui, window)
}

/// 打開「背景執行」，展開或收起進階那一節
pub fn show_advanced(gui: &Gui, open: bool) {
    show(gui, None, Some("run"), None, None);
    if let Some(window) = gui.window.upgrade() {
        window.global::<Settings<'_>>().set_advanced(open);
    }
}

/// 裝的東西或設定改了：extension、主題與語系的清單重填
fn refill_installed(gui: &Gui, window: &AppWindow) {
    plugins::fill(gui, window);
    themes::fill(gui, window);
    locales::fill(gui, window);
}

/// 打開設定頁。`section` 是分頁（不給維持上次的）；帶 `directory` 改那個資料夾的設定，
/// 帶 `plugin` 停在那個 plugin 的頁面，帶 `market` 打開那個市集
pub fn show(gui: &Gui, directory: Option<&Path>, section: Option<&str>, plugin: Option<&str>, market: Option<&str>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let settings = window.global::<Settings<'_>>();
    let opened = window.get_page() == PAGE_SETTINGS;
    // 打到一半就換頁：欄位來不及說它失去焦點
    let saved = flush(gui, &window);
    // 正在改某個資料夾時要去只有全域才有的分頁：先回全域；有沒儲存的改動就留在原地
    let global = plugin.is_some() || market.is_some() || section.is_some_and(is_global);
    if opened && global && directory.is_none() && gui.settings_target.borrow().is_some() {
        select(gui, None);
        if gui.settings_target.borrow().is_some() {
            return;
        }
    }
    let target = gui.settings_target.borrow().clone();
    // 打開設定頁預設看全域；開著的時候換分頁不換層級
    if !opened || directory.is_some() || plugin.is_some() || market.is_some() {
        gui.settings_target.replace(directory.map(Path::to_path_buf));
    }
    if !opened {
        search::clear(&window);
    }
    settings.set_found(SharedString::new());
    let before = settings.get_section();
    let of_plugin = plugin.map(|id| Kind::of_id(&gui.context.borrow(), id).page());
    if let Some(wanted) = of_plugin.or(section) {
        settings.set_section(folder::landing(wanted, gui.settings_target.borrow().is_some()).into());
    }
    // 換分頁時上一頁的搜尋與篩選不帶過去
    if settings.get_section() != before {
        settings.set_search(SharedString::new());
        settings.set_tag_index(0);
    }
    settings.set_market(market.unwrap_or_default().into());
    window.global::<Scan<'_>>().set_open(false);
    if saved {
        settings.set_message(SharedString::new());
    }
    window.set_page(PAGE_SETTINGS);
    // 已經在設定頁、層級沒換時不重填整頁，沒儲存的改動才不會掉
    let outcome = if opened && *gui.settings_target.borrow() == target {
        folder::fill(gui, &window);
        // 這幾頁的清單跟著分頁走；其他分頁不必讀 plugin 與市集
        let page = settings.get_section();
        if page == "market" || Kind::ALL.iter().any(|one| one.page() == page.as_str()) {
            refill_installed(gui, &window);
        }
        claude::fill(gui, &window);
        fill_workspace(gui, &window)
    } else {
        fill(gui, &window)
    };
    if let Err(problem) = outcome {
        settings.set_message(problem.to_string().into());
    }
    plugins::open(gui, &window, plugin.unwrap_or_default());
    highlight(gui, &window);
    if !opened || settings.get_section() != before {
        claude::opened(gui, &window);
    }
}

/// 側欄標出目前改的資料夾
fn highlight(gui: &Gui, window: &AppWindow) {
    let key = gui.settings_target.borrow().as_ref().map(|one| format!("{DIRECTORY_PREFIX}{}", one.display()));
    cards::highlight(window, &key.unwrap_or_default());
    gui.refresh();
}

/// 側欄點了資料夾或 repo（`None` 是點空白處，回到全域）。改動存不進去時不換
pub fn select(gui: &Gui, directory: Option<PathBuf>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    if *gui.settings_target.borrow() == directory {
        return;
    }
    let settings = window.global::<Settings<'_>>();
    // 上一層還有存不進去的：留在原地，原因已經寫在頁面上
    if !flush(gui, &window) {
        return;
    }
    gui.settings_target.replace(directory);
    settings.set_message(SharedString::new());
    if let Err(problem) = fill(gui, &window) {
        settings.set_message(problem.to_string().into());
    }
    highlight(gui, &window);
}

/// 設定裡「移除…」：回主畫面選到那個 worktree，走原本的移除流程
fn remove_worktree(gui: &Gui, window: &AppWindow, path: &str) {
    leave(window);
    gui.select_now(&format!("{DIRECTORY_PREFIX}{path}"));
    window.invoke_remove_worktree();
}

fn trust(gui: &Gui, window: &AppWindow) {
    let Some(folder) = gui.settings_target.borrow().clone() else {
        return;
    };
    let seen = window.global::<Settings<'_>>().get_untrusted();
    let outcome = config::trust(&gui.context.borrow(), &folder, &seen);
    finish(gui, window, outcome, tr("Trusted"));
}

/// 離開設定頁，回到主畫面
pub fn leave(window: &AppWindow) {
    window.set_page(0);
}

/// 離開設定頁：還有存不進去的改動就先問要不要放棄
fn close(gui: &Gui, window: &AppWindow) {
    if flush(gui, window) {
        leave(window);
        // 側欄馬上換回完整的樹與主畫面的選取
        gui.refresh();
    } else {
        super::dialogs::ask_confirm(
            gui,
            window,
            [tr("Discard changes"), tr("Some changes could not be saved. Discard them?"), "", tr("Discard")],
            super::dialogs::Confirm::DiscardSettings,
        );
    }
}

/// 現在停在左下角哪一顆按鈕的頁面：Plugins 底下的、快捷鍵，空的是其他設定
fn side(window: &AppWindow) -> &'static str {
    let settings = window.global::<Settings<'_>>();
    match settings.get_section().as_str() {
        SHORTCUTS => SHORTCUTS,
        _ if settings.get_in_plugins() => PLUGIN_GROUP,
        _ => "",
    }
}

/// 左下角的「設定」「Plugin」「快捷鍵」：打開那一邊的分頁，已經在那一邊就離開
fn toggle(gui: &Gui, window: &AppWindow, wanted: &str) {
    let now = side(window);
    if window.get_page() == PAGE_SETTINGS && now == wanted {
        return close(gui, window);
    }
    let section = if wanted.is_empty() {
        // 上次停在另外兩邊：回到第一個一般分頁
        GROUPS.first().map(|group| group.id).filter(|_| !now.is_empty())
    } else {
        Some(wanted)
    };
    show(gui, None, section, None, None);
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
        settings.set_message(
            tr("The settings file was changed elsewhere; saving only writes what you changed on this page").into(),
        );
    }
}

/// 語系換了：整頁重填，還沒儲存的改動照樣留著
pub fn relabel(gui: &Gui) {
    let Some(window) = gui.window.upgrade().filter(|window| window.get_page() == PAGE_SETTINGS) else {
        return;
    };
    let edited: Vec<SettingRow> = window.global::<Settings<'_>>().get_rows().iter().collect();
    if let Err(problem) = fill(gui, &window) {
        gui.say(&problem.to_string());
    }
    rows::keep_edits(&window, &edited);
}

fn write(gui: &Gui, changes: &[Change]) -> Outcome {
    {
        let context = gui.context.borrow();
        config::set_global(&context, changes)?;
    }
    saved(gui)
}

/// 全域設定檔剛由這個視窗寫好：重讀
fn saved(gui: &Gui) -> Outcome {
    {
        let mut context = gui.context.borrow_mut();
        context.config = Config::load(&context.local.config_file())?;
    }
    // 自己寫的：記下修改時間，免得被當成別處改過、把結果訊息清掉
    gui.seen.set(external::stamps(gui));
    gui.fill_form();
    Ok(())
}

/// 快捷鍵改好了：重讀設定，分頁的內容跟著換；這一頁其他沒存的不動
pub fn reload(gui: &Gui, window: &AppWindow) -> Outcome {
    saved(gui)?;
    folder::fill(gui, window);
    Ok(())
}

/// 寫進目前改的層級
fn store(gui: &Gui, changes: &[Change]) -> Outcome {
    let folder = gui.settings_target.borrow().clone();
    folder.map_or_else(|| write(gui, changes), |one| config::set(&gui.context.borrow(), &one, changes))
}

/// 做完重填並顯示結果
fn finish(gui: &Gui, window: &AppWindow, outcome: Outcome, done: &str) {
    let settings = window.global::<Settings<'_>>();
    match outcome.and_then(|()| fill(gui, window)) {
        Ok(()) => settings.set_message(done.into()),
        Err(problem) => settings.set_message(problem.to_string().into()),
    }
}

/// 把這一頁改過的存起來；沒改就什麼都不做。存不進去時原因寫在頁面上，改的內容留著，回傳 `false`
pub fn flush(gui: &Gui, window: &AppWindow) -> bool {
    let found = match rows::changes(window) {
        Ok(found) if found.is_empty() => return true,
        found => found.map_err(Problem::Refused),
    };
    let outcome = found.and_then(|found| store(gui, &found));
    let settings = window.global::<Settings<'_>>();
    let refilled = outcome.and_then(|()| {
        settings.set_message(SharedString::new());
        fill_rows(gui, window)?;
        layers::fill(gui, window)
    });
    if let Err(problem) = refilled {
        settings.set_message(problem.to_string().into());
        if window.get_page() != PAGE_SETTINGS {
            gui.say(&problem.to_string());
        }
        return false;
    }
    folder::fill(gui, window);
    true
}

/// 放棄存不進去的改動，離開
pub fn discard(gui: &Gui, window: &AppWindow) {
    if let Err(problem) = fill_rows(gui, window) {
        gui.say(&problem.to_string());
    }
    leave(window);
}

fn add_root(gui: &Gui, window: &AppWindow) {
    if let Some(path) = rfd::FileDialog::new().pick_folder() {
        let outcome = worktree::add_root(&gui.context.borrow(), &path);
        change_roots(gui, window, outcome);
    }
}

fn change_roots(gui: &Gui, window: &AppWindow, outcome: Outcome) {
    let message = outcome.and_then(|()| fill_workspace(gui, window)).err().map_or_default(|one| one.to_string());
    window.global::<Settings<'_>>().set_message(message.into());
    gui.rescan();
}

/// 原本內建的書籤搬到市集了
pub fn offer_bookmarks(gui: &Gui, window: &AppWindow) {
    market::offer_bookmarks(gui, window);
}

pub fn offer_confirmed(gui: &Gui, window: &AppWindow) {
    market::offer_confirmed(gui, window);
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
    refill_installed(gui, &window);
    addons::forget(gui);
    // 已經離開設定頁的話，在主畫面告訴使用者
    if window.get_page() != PAGE_SETTINGS {
        gui.say(&message);
    }
    gui.refresh();
    market::show_offered(gui, &window);
}

/// 掃描做完，或照它的結果裝好、移除了
pub fn scanned(gui: &Gui, found: scan::Scanned) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    window.global::<Settings<'_>>().set_market_busy(false);
    scan::finished(gui, &window, found.result);
    if let Some(done) = found.done {
        market_changed(gui, done);
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    claude::bind(window, gui);
    market::bind(window, gui);
    scan::bind(window, gui);
    plugins::bind(window, gui);
    search::bind(window, gui);
    let settings = window.global::<Settings<'_>>();
    // 同一顆「設定」按鈕打開與離開
    on!(gui, window, on_settings, |target, shown| toggle(&target, &shown, ""));
    on!(gui, window, on_plugins, |target, shown| toggle(&target, &shown, PLUGIN_GROUP));
    on!(gui, window, on_shortcuts, |target, shown| toggle(&target, &shown, SHORTCUTS));
    on!(gui, window, on_deselect, |target, shown| {
        if shown.get_page() == PAGE_SETTINGS {
            select(&target, None);
        } else {
            target.select("");
        }
    });
    themes::bind(window, gui);
    locales::bind(window, gui);
    on!(gui, settings, on_restart, |target, _shown| restart::ask(&target));
    on!(gui, settings, on_trust_folder, |target, shown| trust(&target, &shown));
    on!(gui, settings, on_remove_worktree, |target, shown, path| remove_worktree(&target, &shown, &path));
    on!(gui, settings, on_save, |target, shown| flush(&target, &shown));
    on!(gui, settings, on_show_section, |target, _shown, section| show(&target, None, Some(&section), None, None));
    on!(gui, settings, on_filter_plugins, |target, shown| plugins::filter(&target, &shown));
    on!(gui, settings, on_open_plugin, |target, shown, id| plugins::open(&target, &shown, &id));
    on!(gui, settings, on_set_plugin_enabled, |target, shown, id, enabled| {
        plugins::set_enabled(&target, &shown, &[id.to_string()], enabled);
    });
    on!(gui, settings, on_set_grant, |target, shown, id, permission, on| plugins::set_grant(
        &target,
        &shown,
        &id,
        &permission,
        on
    ));
    on!(gui, settings, on_reset, |target, shown, key| {
        rows::reset(&shown, &key);
        flush(&target, &shown);
    });
    on!(gui, settings, on_pick_app, |target, shown, key| {
        rows::pick_app(&shown, &key);
        flush(&target, &shown);
    });
    let apps = window.global::<FileApps<'_>>();
    on!(gui, apps, on_pick, |target, shown, extension| sections::apps::pick(&target, &shown, &extension));
    on!(gui, apps, on_remove, |target, shown, extension| {
        sections::apps::set(&target, &shown, &extension, None);
    });
    on!(gui, window.global::<About<'_>>(), on_reveal, |target, shown, path| {
        if let Err(problem) = sections::about::reveal(&path) {
            finish(&target, &shown, Err(problem), "");
        }
    });
    on!(gui, settings, on_add_root, |target, shown| add_root(&target, &shown));
    on!(gui, settings, on_remove_root, |target, shown, path| {
        let outcome = worktree::remove_root(&target.context.borrow(), Path::new(path.as_str()));
        change_roots(&target, &shown, outcome);
    });
}
