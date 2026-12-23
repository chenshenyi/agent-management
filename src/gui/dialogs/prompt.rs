//! 輸入一個名稱的對話框（重新命名 session、新增與重新命名檔案），以及一般的確認對話框。

use std::rc::Rc;

use slint::ComponentHandle as _;

use super::super::Gui;
use super::super::addons;
use super::super::inspector;
use super::super::main::events::{remove_session, selected_session};
use super::super::ui::{AppWindow, DialogKind, Dialogs};
use super::super::{restart, settings, web};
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
    gui.dialog.borrow_mut().confirm = Some(then);
    open(window, DialogKind::Confirm);
}

/// 目前選到的 session 開改名對話框
pub fn open_rename_session(gui: &Gui, window: &AppWindow) {
    let Some(found) = selected_session(gui) else {
        return gui.say(tr("Select a session first"));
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
        Prompt::Plugin { action, item } => {
            close(window);
            addons::tab::act_with_input(gui, Some(item).filter(|one| !one.is_empty()), action, text);
        }
    }
}

fn confirm_action(gui: &Gui) {
    let Some(action) = gui.dialog.borrow().confirm.clone() else {
        return;
    };
    match action {
        Confirm::Plugin { action, item } => {
            if let Some(shown) = gui.window.upgrade() {
                close(&shown);
            }
            addons::tab::act_with_input(gui, Some(item).filter(|one| !one.is_empty()), action, String::new());
        }
        Confirm::Past(id) => inspector::forget_past(gui, &id),
        Confirm::DiscardSettings => {
            if let Some(shown) = gui.window.upgrade() {
                close(&shown);
                settings::discard(gui, &shown);
            }
        }
        Confirm::Restart => {
            if let Some(shown) = gui.window.upgrade() {
                close(&shown);
            }
            restart::start(gui);
        }
        Confirm::ClearWebsites => {
            if let Some(shown) = gui.window.upgrade() {
                close(&shown);
            }
            web::clear(gui);
        }
        Confirm::Claude { page, action, item } => {
            if let Some(shown) = gui.window.upgrade() {
                close(&shown);
            }
            settings::claude::confirmed(gui, page, &action, &item);
        }
        Confirm::InstallPlugin => {
            if let Some(shown) = gui.window.upgrade() {
                close(&shown);
            }
            settings::install_confirmed(gui);
        }
        Confirm::RemoveSession => {
            if let Some(shown) = gui.window.upgrade() {
                close(&shown);
            }
            remove_session(gui);
        }
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let dialogs = window.global::<Dialogs<'_>>();
    let prompting = Rc::clone(gui);
    dialogs.on_confirm_prompt(move || {
        if let Some(shown) = prompting.window.upgrade() {
            confirm_prompt(&prompting, &shown);
        }
    });
    let confirming = Rc::clone(gui);
    dialogs.on_confirm_action(move || confirm_action(&confirming));
}
