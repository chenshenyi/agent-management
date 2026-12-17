//! 開啟 session 的對話框：標題與任務。

use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::super::Gui;
use super::super::main::events::{selected_directory, start};
use super::super::ui::{AppWindow, DialogKind, Dialogs};
use super::{close, open};

/// 在目前選到的資料夾開對話框
pub fn open_new(gui: &Gui, window: &AppWindow) {
    if let Err(problem) = selected_directory(gui) {
        return gui.say(&problem.to_string());
    }
    let dialogs = window.global::<Dialogs<'_>>();
    dialogs.set_session_title(SharedString::new());
    dialogs.set_session_prompt(SharedString::new());
    open(window, DialogKind::Session);
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let target = Rc::clone(gui);
    window.global::<Dialogs<'_>>().on_start_session(move |terminal| {
        let Some(shown) = target.window.upgrade() else {
            return;
        };
        let dialogs = shown.global::<Dialogs<'_>>();
        let (title, prompt) = (dialogs.get_session_title().to_string(), dialogs.get_session_prompt().to_string());
        // 失敗的原因顯示在主畫面下方，不留著對話框
        close(&shown);
        start(&target, &title, &prompt, terminal);
    });
}
