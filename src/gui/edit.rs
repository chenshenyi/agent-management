//! 編輯選單（Cmd+C/V/X/A/Z）：選單接手快捷鍵，再把動作送給取得焦點的輸入框。
//! 不靠鍵盤事件直接送到輸入框，因為注音等輸入法開著時 Cmd+V 到不了；貼上也不用 Slint 內建的剪貼簿，
//! 直接讀 `pbpaste`，貼上的文字一個字一個字打進去。

use slint::platform::WindowEvent;
use slint::{ComponentHandle as _, SharedString};

use super::ui::{AppWindow, Edit};
use crate::system::paths;

/// Slint 的修飾鍵字元（Control 在 macOS 上是 Cmd）
const COMMAND: &str = "\u{11}";
const SHIFT: &str = "\u{10}";
/// 一次最多貼這麼多字，避免剪貼簿裡是整份大檔案時卡住視窗
const PASTE_LIMIT: usize = 50_000;

pub fn bind(window: &AppWindow) {
    let weak = window.as_weak();
    window.global::<Edit<'_>>().on_act(move |action| {
        let Some(window) = weak.upgrade() else {
            return;
        };
        if action == "paste" {
            paste(&window);
        } else {
            shortcut(&window, &action);
        }
    });
}

fn press(window: &AppWindow, text: &str) {
    let text = SharedString::from(text);
    window.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.window().dispatch_event(WindowEvent::KeyReleased { text });
}

/// 拷貝、剪下、全選、還原、重做：照原本的鍵盤快捷鍵送給輸入框
fn shortcut(window: &AppWindow, action: &str) {
    let key = match action {
        "copy" => "c",
        "cut" => "x",
        "select-all" => "a",
        "undo" | "redo" => "z",
        _ => return,
    };
    let slint_window = window.window();
    let hold = |text: &str| slint_window.dispatch_event(WindowEvent::KeyPressed { text: text.into() });
    let release = |text: &str| slint_window.dispatch_event(WindowEvent::KeyReleased { text: text.into() });
    hold(COMMAND);
    if action == "redo" {
        hold(SHIFT);
    }
    press(window, key);
    if action == "redo" {
        release(SHIFT);
    }
    release(COMMAND);
}

fn paste(window: &AppWindow) {
    let Ok(output) = paths::command("pbpaste").env("LANG", "en_US.UTF-8").output() else {
        return;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let multiline = window.global::<Edit<'_>>().get_multiline();
    for one in text.chars().take(PASTE_LIMIT) {
        match one {
            '\r' => {}
            '\n' if multiline => press(window, "\n"),
            '\n' | '\t' => press(window, " "),
            other if other.is_control() => {}
            other => press(window, &other.to_string()),
        }
    }
}
