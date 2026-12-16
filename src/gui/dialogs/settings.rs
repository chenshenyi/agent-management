//! 總設定：終端機與開啟檔案用的 App。

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::super::Gui;
use super::super::ui::{AppWindow, DialogKind, Dialogs, FileRule};
use super::super::view::list;
use super::{check, close, open};
use crate::system::config::{self, Config, OpenWith, Terminal};
use crate::system::problem::Outcome;

const TERMINALS: [&str; 7] = ["Terminal", "iTerm", "Ghostty", "Warp", "kitty", "Alacritty", "WezTerm"];
const TESTED: &str = "Terminal";
const UNTESTED: &str = "（未實測）";
const CUSTOM: &str = "自訂指令";

fn installed(app: &str, home: &Path) -> bool {
    let folders =
        [PathBuf::from("/Applications"), PathBuf::from("/System/Applications/Utilities"), home.join("Applications")];
    folders.iter().any(|folder| folder.join(format!("{app}.app")).is_dir())
}

/// 選單上的終端機：裝了的、目前設定的
fn terminals(current: &str, home: &Path) -> Vec<String> {
    let mut found: Vec<String> =
        TERMINALS.iter().filter(|app| installed(app, home)).map(|&app| app.to_owned()).collect();
    if !found.iter().any(|app| app == current) {
        found.push(current.to_owned());
    }
    found
}

fn label(app: &str) -> SharedString {
    if app == TESTED { app.into() } else { format!("{app}{UNTESTED}").into() }
}

fn show_files(gui: &Gui, window: &AppWindow) {
    let rules = gui
        .dialog
        .borrow()
        .files
        .iter()
        .map(|(extension, app)| FileRule { extension: extension.into(), app: app.into() })
        .collect();
    window.global::<Dialogs<'_>>().set_files(list(rules));
}

fn open_settings(gui: &Gui, window: &AppWindow) -> Outcome {
    let context = gui.context.borrow();
    // 重讀：使用者可能剛手改過檔案
    let config = Config::load(&context.local.config_file())?;
    let dialogs = window.global::<Dialogs<'_>>();
    let apps = terminals(&config.terminal.app, &context.local.home);
    let custom = !config.terminal.command.is_empty();
    let index =
        if custom { apps.len() } else { apps.iter().position(|app| *app == config.terminal.app).unwrap_or_default() };
    let mut labels: Vec<SharedString> = apps.iter().map(|app| label(app)).collect();
    labels.push(CUSTOM.into());
    dialogs.set_terminals(list(labels));
    dialogs.set_terminal_index(i32::try_from(index).unwrap_or_default());
    dialogs.set_custom_command(config.terminal.command.join("\n").into());
    dialogs.set_folder_app(config.open.folder.into());
    dialogs.set_diff_app(config.open.diff.into());
    dialogs.set_new_extension(SharedString::new());
    dialogs.set_new_app(SharedString::new());
    {
        let mut state = gui.dialog.borrow_mut();
        state.files = config.open.files;
        state.terminals = apps;
    }
    show_files(gui, window);
    open(window, DialogKind::Settings);
    Ok(())
}

fn save(gui: &Gui, window: &AppWindow) -> Outcome {
    let dialogs = window.global::<Dialogs<'_>>();
    let mut context = gui.context.borrow_mut();
    let current = Config::load(&context.local.config_file())?;
    let index = usize::try_from(dialogs.get_terminal_index()).unwrap_or_default();
    let terminal = match gui.dialog.borrow().terminals.get(index) {
        Some(app) => Terminal { app: app.clone(), command: Vec::new() },
        None => Terminal {
            app: current.terminal.app,
            command: dialogs.get_custom_command().lines().filter(|line| !line.is_empty()).map(str::to_owned).collect(),
        },
    };
    let folder = dialogs.get_folder_app().trim().to_owned();
    let open_with = OpenWith {
        folder: if folder.is_empty() { OpenWith::default().folder } else { folder },
        diff: dialogs.get_diff_app().trim().to_owned(),
        files: gui.dialog.borrow().files.clone(),
    };
    config::save(&context.local.config_file(), &terminal, &open_with)?;
    context.config = Config::load(&context.local.config_file())?;
    Ok(())
}

fn pick_app(window: &AppWindow, target: &str) {
    let picked = rfd::FileDialog::new().set_directory("/Applications").add_filter("App", &["app"]).pick_file();
    let Some(path) = picked else {
        return;
    };
    let app = SharedString::from(path.display().to_string());
    let dialogs = window.global::<Dialogs<'_>>();
    match target {
        "folder" => dialogs.set_folder_app(app),
        "diff" => dialogs.set_diff_app(app),
        _ => dialogs.set_new_app(app),
    }
}

fn add_rule(gui: &Gui, window: &AppWindow) {
    let dialogs = window.global::<Dialogs<'_>>();
    let extension = dialogs.get_new_extension().trim().trim_start_matches('.').to_lowercase();
    let app = dialogs.get_new_app().trim().to_owned();
    if extension.is_empty() || app.is_empty() {
        return;
    }
    gui.dialog.borrow_mut().files.insert(extension, app);
    dialogs.set_new_extension(SharedString::new());
    dialogs.set_new_app(SharedString::new());
    show_files(gui, window);
}

fn remove_rule(gui: &Gui, window: &AppWindow, index: i32) {
    let extension = usize::try_from(index).ok().and_then(|index| gui.dialog.borrow().files.keys().nth(index).cloned());
    if let Some(extension) = extension {
        gui.dialog.borrow_mut().files.remove(&extension);
        show_files(gui, window);
    }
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
    let dialogs = window.global::<Dialogs<'_>>();
    on!(window, on_settings, |target, shown| {
        if let Err(problem) = open_settings(&target, &shown) {
            target.say(&problem.to_string());
        }
    });
    on!(dialogs, on_pick_app, |target, shown, kind| pick_app(&shown, &kind));
    on!(dialogs, on_add_file_rule, |target, shown| add_rule(&target, &shown));
    on!(dialogs, on_remove_file_rule, |target, shown, index| remove_rule(&target, &shown, index));
    on!(dialogs, on_save_settings, |target, shown| {
        if check(&shown, save(&target, &shown)).is_some() {
            close(&shown);
            target.fill_form();
        }
    });
}
