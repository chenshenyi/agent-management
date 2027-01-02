//! 輸入一個名稱的對話框（重新命名 session、新增與重新命名檔案），以及一般的確認對話框。

use std::rc::Rc;

use slint::ComponentHandle as _;

use super::super::Gui;
use super::super::addons;
use super::super::inspector;
use super::super::main::events::selected_session;
use super::super::main::marks;
use super::super::ui::{AppWindow, DialogKind, Dialogs};
use super::super::{chrome, restart, settings, terminal, web};
use super::{Confirm, Prompt, check, close, open};
use crate::actions::Context;
use crate::actions::session;
use am_core::locale::tr;
use am_core::problem::Problem;

/// 開輸入名稱的對話框；`initial` 是一開始填的字
pub fn ask_name(gui: &Gui, window: &AppWindow, heading: &str, initial: &str, then: Prompt) {
    let dialogs = window.global::<Dialogs<'_>>();
    dialogs.set_prompt_heading(heading.into());
    dialogs.set_prompt_text(initial.into());
    gui.dialog.borrow_mut().prompt = Some(then);
    open(window, DialogKind::Prompt);
}

/// 開確認對話框；`warning` 空字串就不顯示
pub fn ask_confirm(gui: &Gui, window: &AppWindow, texts: [&str; 4], then: Confirm) {
    let [heading, body, warning, label] = texts;
    let dialogs = window.global::<Dialogs<'_>>();
    dialogs.set_confirm_heading(heading.into());
    dialogs.set_confirm_body(body.into());
    dialogs.set_confirm_warning(warning.into());
    dialogs.set_confirm_label(label.into());
    dialogs.set_confirm_safe(false);
    gui.dialog.borrow_mut().confirm = Some(then);
    open(window, DialogKind::Confirm);
}

/// 目前選到的 session 開改名對話框
pub fn open_rename_session(gui: &Gui, window: &AppWindow) {
    let Some(found) = selected_session(gui) else {
        return gui.warn(tr("Select a session first"));
    };
    ask_name(gui, window, tr("Rename session"), &found.title, Prompt::RenameSession(found.id));
}

fn confirm_prompt(gui: &Gui, window: &AppWindow) {
    let Some(prompt) = gui.dialog.borrow().prompt.clone() else {
        return;
    };
    let text = window.global::<Dialogs<'_>>().get_prompt_text().to_string();
    match prompt {
        Prompt::RenameSession(id) => {
            let work = move |context: &Context| {
                let found =
                    context.store.get(&id)?.ok_or_else(|| Problem::Refused(tr("This session is gone").to_owned()))?;
                session::rename(context, &found, &text)
            };
            gui.spawn(tr("Saving…"), work, |done, outcome| {
                let Some(shown) = done.window.upgrade() else {
                    return;
                };
                if check(&shown, outcome).is_some() {
                    close(&shown);
                    done.refresh();
                }
            });
        }
        Prompt::Note(path) => {
            close(window);
            marks::write(gui, &path, &text);
        }
        Prompt::Plugin { name, action, item } => {
            close(window);
            addons::tab::act_with_input(gui, &name, Some(item).filter(|one| !one.is_empty()), action, text);
        }
    }
}

fn confirm_action(gui: &Gui, window: &AppWindow) {
    let Some(action) = gui.dialog.borrow().confirm.clone() else {
        return;
    };
    // 刪除做完才關：沒刪成的原因寫在對話框裡
    if !matches!(action, Confirm::Delete(_)) {
        close(window);
    }
    match action {
        Confirm::Plugin { name, action, item } => {
            addons::tab::act_with_input(gui, &name, Some(item).filter(|one| !one.is_empty()), action, String::new());
        }
        Confirm::Delete(plan) => super::delete::run(gui, plan),
        Confirm::DiscardSettings => settings::discard(gui, window),
        Confirm::Restart => restart::start(gui),
        Confirm::Quit => chrome::quit::now(gui),
        Confirm::CloseTerminal(id) => terminal::remove(gui, &id),
        Confirm::ClearWebsites => web::clear(gui),
        Confirm::Claude { page, action, item } => settings::claude::confirmed(gui, page, &action, &item),
        Confirm::InstallPlugin => settings::install_confirmed(gui),
        Confirm::OfferBookmarks => settings::offer_confirmed(gui, window),
        Confirm::Sheet(removal) => inspector::remove_from_sheet(gui, removal),
        Confirm::Restack(path) => super::worktree::run_restack(gui, path),
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let dialogs = window.global::<Dialogs<'_>>();
    on!(gui, dialogs, on_confirm_prompt, |target, shown| confirm_prompt(&target, &shown));
    on!(gui, dialogs, on_confirm_action, |target, shown| confirm_action(&target, &shown));
}
