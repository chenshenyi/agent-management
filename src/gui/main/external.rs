//! 視窗外面來的變化：命令列改了檔案、或送指令給視窗。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use slint::ComponentHandle as _;

use super::super::chrome::said;
use super::super::ui::Usage;
use super::super::{Gui, addons, dialogs, inspector, restart, settings, terminal, web};
use super::conversation::{quote, tasks, turns};
use super::events::{self, DIRECTORY_PREFIX};
use super::monitors::{attention, usage};
use super::{filters, queue};
use crate::actions::plugins;
use crate::gui::addons::tabs::forge::{issue, mr};
use crate::model::panel::{Command, Fold, Tab};
use crate::system::config::Config;
use am_plugin::Jump;

/// 視窗跟著看的檔案上次看到的修改時間
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stamps {
    workspace: Option<SystemTime>,
    config: Option<SystemTime>,
    /// 安裝、解除安裝 plugin 或下載翻譯之後的記號
    plugins: Option<SystemTime>,
}

pub fn stamps(gui: &Gui) -> Stamps {
    let context = gui.context.borrow();
    let modified = |path: PathBuf| fs::metadata(path).and_then(|metadata| metadata.modified()).ok();
    Stamps {
        workspace: modified(context.local.workspace_file()),
        config: modified(context.local.config_file()),
        plugins: modified(plugins::changed_marker(&context)),
    }
}

/// 命令列（或手動）改了工作區或設定檔就跟上
pub fn follow_files(gui: &Gui) {
    let now = stamps(gui);
    let before = gui.seen.replace(now);
    if now.workspace != before.workspace {
        gui.rescan();
    }
    if now.plugins != before.plugins {
        // 用的語系或主題可能剛被裝上或解除安裝
        addons::forget(gui);
    }
    if now.config != before.config || now.plugins != before.plugins {
        gui.completion.forget();
        let loaded = Config::load(&gui.context.borrow().local.config_file());
        match loaded {
            Ok(config) => {
                gui.context.borrow_mut().config = config;
                gui.fill_form();
                if let Some(window) = gui.window.upgrade() {
                    settings::follow(gui, &window);
                }
            }
            Err(problem) => gui.warn(problem),
        }
    }
}

fn show_usage(gui: &Gui) {
    if let Some(window) = gui.window.upgrade() {
        window.set_page(usage::PAGE);
        window.global::<Usage<'_>>().invoke_reload();
    }
}

fn show_commit(gui: &Gui, directory: &Path, hash: String) {
    gui.select_now(&format!("{DIRECTORY_PREFIX}{}", directory.display()));
    inspector::show_commit(gui, hash);
}

/// 命令列送來、還沒做的。送出之後 plugin 才被移除的不做：移除時的收尾已經做過，再打開就沒有人關
fn waiting(gui: &Gui) -> Vec<Command> {
    let commands = gui.panel.take().unwrap_or_else(|problem| {
        gui.warn(problem);
        Vec::new()
    });
    if !commands.is_empty() {
        // 命令前面可能剛改過設定（加回 plugin 再打開它），先跟上再做
        follow_files(gui);
    }
    allowed(commands, |id| gui.enabled(id))
}

fn allowed(commands: Vec<Command>, enabled: impl Fn(&str) -> bool) -> Vec<Command> {
    commands.into_iter().filter(|command| command.plugins().into_iter().all(&enabled)).collect()
}

/// 選到資料夾（絕對路徑）或 session；空的是都不選。設定頁開著時換的是看哪個資料夾的設定
fn select(gui: &Gui, target: &str) {
    let path = Path::new(target);
    if gui.settings_open() {
        if target.is_empty() || path.is_absolute() {
            settings::select(gui, (!target.is_empty()).then(|| path.to_path_buf()));
        }
        return;
    }
    events::show_main(gui);
    if target.is_empty() {
        gui.select_now("");
    } else if path.is_absolute() {
        gui.select_now(&format!("{DIRECTORY_PREFIX}{target}"));
    } else {
        gui.select_now(&format!("session:{target}"));
    }
}

fn show_diff(gui: &Gui, directory: &Path, file: String, staged: bool) {
    // 先選到那個資料夾，右側欄與 diff 才是同一個 repo
    gui.select_now(&format!("{DIRECTORY_PREFIX}{}", directory.display()));
    inspector::show_diff(gui, file, staged);
}

fn show_page(gui: &Gui, directory: &Path, page: Jump) {
    gui.select_now(&format!("{DIRECTORY_PREFIX}{}", directory.display()));
    inspector::show_page(gui, &page.tab, page.action);
}

/// 沒有檔案是收起來
fn file_history(gui: &Gui, directory: &Path, file: &str) {
    if file.is_empty() {
        return addons::tab::jump(gui, "files", "close-history".to_owned());
    }
    gui.select_now(&format!("{DIRECTORY_PREFIX}{}", directory.display()));
    inspector::set_tab(gui, Tab::Files);
    addons::tab::jump(gui, "files", format!("history:{file}"));
}

pub fn run_panel_commands(gui: &Gui) {
    for command in waiting(gui) {
        match command {
            Command::Select { target } => select(gui, &target),
            Command::Toggle { target } => events::toggle(gui, &format!("{DIRECTORY_PREFIX}{}", target.display())),
            Command::Settings { directory, section, plugin, market } => {
                settings::show(gui, directory.as_deref(), section.as_deref(), plugin.as_deref(), market.as_deref());
            }
            Command::ScanLanguages => settings::scan::open(gui),
            Command::Rescan => gui.rescan(),
            Command::Web(action) => web::act(gui, action),
            Command::Terminal(action) => terminal::act(gui, action),
            Command::Notice { open } => said::act(gui, open),
            Command::Restart => restart::request(gui),
            Command::Compose { text } => quote::compose(gui, &text),
            Command::ExternalAction { name, press } => addons::act(gui, &name, &press),
            Command::Pick { on } => dialogs::set_pick(gui, on),
            Command::Filter { keys } => filters::set(gui, keys.into_iter().collect()),
            Command::Turn { page } => turns::jump(gui, page.and_then(|number| number.checked_sub(1))),
            Command::Earlier => turns::show_earlier(gui),
            Command::Chat { session, turn } => dialogs::jump::open_turn(gui, &session, turn),
            Command::Usage => show_usage(gui),
            Command::Jump { to } => dialogs::jump::show(gui, to),
            Command::Waiting => attention::show_page(gui),
            Command::Sidebar { side, open } => inspector::set_sidebar(gui, side, open),
            Command::Tab { tab } => inspector::set_tab(gui, tab),
            Command::ExternalTab { name } => addons::tab::choose(gui, &name),
            Command::TabRow(change) => addons::tab::rearrange(gui, change),
            Command::Width { side, width } => inspector::set_width(gui, side, width),
            Command::View { path, line } => inspector::show_file(gui, &path, line),
            Command::Commit { directory, hash } => show_commit(gui, &directory, hash),
            Command::Request { directory, url } => show_page(gui, &directory, mr::opens(&url)),
            Command::Issue { directory, number } => show_page(gui, &directory, issue::opens(number)),
            Command::SearchView { view } => inspector::set_search_view(gui, view),
            Command::ChangesView { view } => inspector::set_changes_view(gui, view),
            Command::FilesView { view } => inspector::set_files_view(gui, view),
            Command::Queue(Fold { open }) => queue::fold(gui, !open),
            Command::Message(Fold { open }) => turns::unfold(gui, open),
            Command::Advanced(Fold { open }) => settings::show_advanced(gui, open),
            Command::Tasks(Fold { open }) => tasks::fold(gui, !open),
            Command::Task { id } => inspector::show_task(gui, &id),
            Command::Context => dialogs::conversation::context::show(gui),
            Command::Comments(Fold { open }) => inspector::fold_comments(gui, !open),
            Command::Table(wanted) => inspector::show_table(gui, wanted.name, wanted.rows.into()),
            Command::Source { on } => inspector::show_source(gui, on),
            Command::Edit { step, text } => inspector::edit_file(gui, step, text.as_deref()),
            Command::Wrap { on } => inspector::set_wrap(gui, on),
            Command::Single { on } => inspector::set_single(gui, on),
            Command::Display { item, show } => inspector::set_display(gui, item, show),
            Command::History { scope } => inspector::set_history_scope(gui, scope),
            Command::Section { section, open } => inspector::set_section(gui, section, open),
            Command::Blame { on } => inspector::set_blame(gui, on),
            Command::FileHistory { directory, file } => file_history(gui, &directory, &file),
            Command::Diff { directory, file, staged } => show_diff(gui, &directory, file, staged),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::allowed;
    use crate::model::panel::{Command, JumpTo, Tab};

    #[test]
    fn commands_of_a_plugin_removed_meanwhile_are_dropped() {
        let sent = vec![
            Command::Usage,
            Command::Rescan,
            Command::Waiting,
            Command::Tab { tab: Tab::Git },
            Command::Jump { to: JumpTo::Chats },
            Command::FileHistory { directory: PathBuf::new(), file: "a.txt".to_owned() },
        ];
        let kept = allowed(sent, |id| !["usage", "attention", "chats", "files"].contains(&id));
        assert_eq!(kept, [Command::Rescan, Command::Tab { tab: Tab::Git }]);
    }
}
