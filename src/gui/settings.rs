//! 設定頁：列照 `model::settings` 的表產生，儲存走跟命令列 `config` 相同的寫入。

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString};

use super::Gui;
use super::main::view::{list, short};
use super::ui::{AppWindow, LocationRow, RootRow, SettingRow, Settings};
use crate::actions::worktree;
use crate::model::settings::{FILES_PREFIX, Kind, SETTINGS, Section, change, values};
use crate::system::config::{Change, Config, apply};
use crate::system::problem::{Outcome, Problem};

const TERMINAL_APP: &str = "terminal.app";
const TERMINALS: [&str; 7] = ["Terminal", "iTerm", "Ghostty", "Warp", "kitty", "Alacritty", "WezTerm"];
const KIND_TEXT: i32 = 0;
const KIND_CHOICE: i32 = 1;
const KIND_LIST: i32 = 2;
const KIND_APP: i32 = 3;
const KIND_MULTILINE: i32 = 4;
const PAGE_SETTINGS: i32 = 1;

fn installed_terminals(current: &str, home: &Path) -> Vec<String> {
    let folders =
        [PathBuf::from("/Applications"), PathBuf::from("/System/Applications/Utilities"), home.join("Applications")];
    let installed = |app: &str| folders.iter().any(|folder| folder.join(format!("{app}.app")).is_dir());
    let mut found: Vec<String> = TERMINALS.iter().filter(|app| installed(app)).map(|&app| app.to_owned()).collect();
    if !found.iter().any(|app| app == current) {
        found.push(current.to_owned());
    }
    found
}

fn row(config: &Config, key: &str, home: &Path) -> SettingRow {
    let found = SETTINGS.iter().find(|one| one.key == key);
    let text = values(config, key).join("\n");
    let mut row = SettingRow {
        key: key.into(),
        label: found
            .map_or_else(|| format!(".{}", key.trim_start_matches(FILES_PREFIX)), |one| one.label.to_owned())
            .into(),
        help: found.map_or("", |one| one.help).into(),
        is_default: values(config, key) == values(&Config::default(), key),
        text: text.as_str().into(),
        loaded: text.as_str().into(),
        ..SettingRow::default()
    };
    let choices: Option<Vec<String>> = match found.map_or(Kind::App, |one| one.kind) {
        // 手改或命令列寫的值不在清單裡也要留著，儲存時才不會被換掉
        Kind::Choice(choices) | Kind::Suggestions(choices) => {
            let mut all: Vec<String> = choices.iter().map(|&one| one.to_owned()).collect();
            if !text.is_empty() && !all.contains(&text) {
                all.push(text.clone());
            }
            Some(all)
        }
        // 終端機從裝了的裡面挑
        _ if key == TERMINAL_APP => Some(installed_terminals(&text, home)),
        kind @ (Kind::Text | Kind::List | Kind::App | Kind::Multiline) => {
            row.kind = match kind {
                Kind::List => KIND_LIST,
                Kind::App => KIND_APP,
                Kind::Multiline => KIND_MULTILINE,
                Kind::Text | Kind::Choice(_) | Kind::Suggestions(_) => KIND_TEXT,
            };
            None
        }
    };
    if let Some(choices) = choices {
        row.kind = KIND_CHOICE;
        row.choice = i32::try_from(choices.iter().position(|one| *one == text).unwrap_or_default()).unwrap_or_default();
        row.choices = list(choices.iter().map(SharedString::from).collect());
    }
    row
}

fn rows(config: &Config, section: Section, home: &Path) -> ModelRc<SettingRow> {
    let fixed = SETTINGS.iter().filter(|one| one.section == section).map(|one| one.key.to_owned());
    let files: Vec<String> = if section == Section::Open {
        config.open.files.keys().map(|extension| format!("{FILES_PREFIX}{extension}")).collect()
    } else {
        Vec::new()
    };
    list(fixed.chain(files).map(|key| row(config, &key, home)).collect())
}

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
        settings.set_terminal(rows(&config, Section::Terminal, home));
        settings.set_run(rows(&config, Section::Run, home));
        settings.set_open(rows(&config, Section::Open, home));
        settings.set_commit(rows(&config, Section::Commit, home));
    }
    settings.set_new_extension(SharedString::new());
    settings.set_new_app(SharedString::new());
    fill_workspace(gui, window)
}

/// 打開設定頁；帶 `repository` 只看它的 worktree 位置
pub fn show(gui: &Gui, repository: Option<&Path>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let settings = window.global::<Settings<'_>>();
    settings.set_focus(repository.map_or_default(|path| path.display().to_string()).into());
    settings.set_message(SharedString::new());
    window.set_page(PAGE_SETTINGS);
    if let Err(problem) = fill(gui, &window) {
        settings.set_message(problem.to_string().into());
    }
}

/// 一列目前的值
fn current(row: &SettingRow) -> Vec<String> {
    let text = if row.kind == KIND_CHOICE {
        let index = usize::try_from(row.choice).unwrap_or_default();
        row.choices.row_data(index).unwrap_or_default()
    } else {
        row.text.clone()
    };
    parts(row.kind, &text)
}

/// 一列的文字拆成要寫的值：多行文字整段是一個值，其他一行一個
fn parts(kind: i32, text: &str) -> Vec<String> {
    if kind == KIND_MULTILINE {
        let whole = text.trim_end();
        return if whole.is_empty() { Vec::new() } else { vec![whole.to_owned()] };
    }
    text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect()
}

/// 使用者在這一頁改過的列。沒動過的不寫，別處（命令列）剛改的值才不會被蓋回去
fn changes(window: &AppWindow) -> Result<Vec<Change>, String> {
    let settings = window.global::<Settings<'_>>();
    let mut found = Vec::new();
    for model in [settings.get_terminal(), settings.get_run(), settings.get_open(), settings.get_commit()] {
        for row in model.iter() {
            let key = row.key.as_str();
            let new = current(&row);
            if row.reset {
                found.push(change(key, None)?);
            } else if new != parts(row.kind, &row.loaded) {
                found.push(change(key, (!new.is_empty()).then_some(new))?);
            }
        }
    }
    Ok(found)
}

/// 離開設定頁，回到主畫面
pub fn leave(window: &AppWindow) {
    window.set_page(0);
}

/// 「關閉」：沒有改動直接離開，有的話先問要不要放棄
fn close(gui: &Gui, window: &AppWindow) {
    if changes(window).is_ok_and(|found| found.is_empty()) {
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
    if changes(window).is_ok_and(|found| found.is_empty()) {
        finish(gui, window, Ok(()), "");
    } else {
        settings.set_message("設定檔在別處改過；儲存只會寫你在這一頁改的項目".into());
    }
}

fn write(gui: &Gui, changes: &[Change]) -> Outcome {
    let mut context = gui.context.borrow_mut();
    let file = context.local.config_file();
    apply(&file, changes)?;
    context.config = Config::load(&file)?;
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
    let outcome = changes(window).map_err(Problem::Refused).and_then(|found| write(gui, &found));
    finish(gui, window, outcome, "已儲存");
}

/// 改某一列；在哪一區都找得到
fn update_row(window: &AppWindow, key: &str, edit: impl Fn(&mut SettingRow)) {
    let settings = window.global::<Settings<'_>>();
    for model in [settings.get_terminal(), settings.get_run(), settings.get_open(), settings.get_commit()] {
        for index in 0..model.row_count() {
            if let Some(mut row) = model.row_data(index)
                && row.key == key
            {
                edit(&mut row);
                model.set_row_data(index, row);
            }
        }
    }
}

fn reset(window: &AppWindow, key: &str) {
    let default = values(&Config::default(), key);
    update_row(window, key, |row| {
        row.reset = true;
        row.text = default.join("\n").into();
        if row.kind == KIND_CHOICE {
            let found = row.choices.iter().position(|one| default.first().is_some_and(|value| one == value.as_str()));
            row.choice = i32::try_from(found.unwrap_or_default()).unwrap_or_default();
        }
    });
}

fn pick_app(window: &AppWindow, target: &str) {
    let picked = rfd::FileDialog::new().set_directory("/Applications").add_filter("App", &["app"]).pick_file();
    let Some(path) = picked else {
        return;
    };
    let app = SharedString::from(path.display().to_string());
    if target == "new" {
        window.global::<Settings<'_>>().set_new_app(app);
        return;
    }
    update_row(window, target, |row| {
        row.text = app.clone();
        row.reset = false;
    });
}

fn add_file_rule(gui: &Gui, window: &AppWindow) {
    let settings = window.global::<Settings<'_>>();
    let extension = settings.get_new_extension().trim().trim_start_matches('.').to_lowercase();
    let app = settings.get_new_app().trim().to_owned();
    // 頁面上其他沒存的改動一起寫入，重填時才不會丟掉
    let outcome = changes(window).map_err(Problem::Refused).and_then(|mut found| {
        found.push(change(&format!("{FILES_PREFIX}{extension}"), Some(vec![app])).map_err(Problem::Refused)?);
        write(gui, &found)
    });
    finish(gui, window, outcome, "已加入");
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

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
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
    on!(window, on_settings, |target, _shown| show(&target, None));
    on!(window, on_location_settings, |target, _shown| {
        if let Ok(repository) = super::main::events::selected_directory(&target) {
            show(&target, Some(&repository));
        }
    });
    on!(settings, on_save, |target, shown| save(&target, &shown));
    on!(settings, on_close, |target, shown| close(&target, &shown));
    on!(settings, on_reload, |target, shown| finish(&target, &shown, Ok(()), ""));
    on!(settings, on_show_all, |target, _shown| show(&target, None));
    on!(settings, on_reset, |_target, shown, key| reset(&shown, &key));
    on!(settings, on_pick_app, |_target, shown, key| pick_app(&shown, &key));
    on!(settings, on_add_file_rule, |target, shown| add_file_rule(&target, &shown));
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
