//! Cmd 快捷鍵：現在每個動作用哪組按鍵（設定的 `shortcuts`）、按下時做什麼，與在設定頁錄下新的按鍵。
//! 選單列的項目由 `NSMenu` 自己比對（`menus/bar`），這裡做的是其他的，與網頁、終端機轉交過來的。

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use am_ime::command;
use slint::winit_030::winit::event::{ElementState, KeyEvent, WindowEvent};
use slint::winit_030::winit::keyboard::{Key as Pressed, NamedKey};
use slint::{ComponentHandle as _, SharedString};

use super::ui::{AppWindow, Keys, Settings};
use super::{Gui, dialogs, menus, native, settings, web};
use crate::actions::look::shortcuts::{self, To};
use crate::model::menubar::Command;
use crate::model::panel::JumpTo;
use crate::model::settings::SHORTCUTS;
use crate::model::shortcuts::bindings::{Bindings, Scope};
use crate::model::shortcuts::key::Key;
use am_core::locale::tr;
use am_core::problem::Outcome;

thread_local! {
    /// 只有畫面執行緒用
    static BINDINGS: RefCell<Bindings> = RefCell::default();
    /// 正在錄按鍵：這段時間選單列不收快捷鍵
    static RECORDING: Cell<bool> = const { Cell::new(false) };
}

pub fn with<T>(read: impl FnOnce(&Bindings) -> T) -> T {
    BINDINGS.with_borrow(read)
}

/// 選單列上這一項的按鍵。正在錄的時候都沒有，才不會先把按鍵收走
pub fn shown(command: Command) -> Option<Key> {
    if RECORDING.get() {
        return None;
    }
    command.id().map_or_else(|| command.key(), |id| with(|one| one.key(id)))
}

fn label(id: &str) -> SharedString {
    with(|one| one.label(id)).into()
}

/// 提示與選單上寫的按鍵
fn fill(window: &AppWindow) {
    let keys = window.global::<Keys<'_>>();
    keys.set_places(label("jump-places"));
    keys.set_files(label("jump-files"));
    keys.set_chats(label("jump-chats"));
    keys.set_find(label("find"));
}

/// 畫面自己收到的按鍵（改檔案時）是哪個動作。`text` 是按下的字，大小寫不拘
fn typed(text: &str, shift: bool, option: bool) -> SharedString {
    let mut letters = text.chars();
    let (Some(letter), None) = (letters.next(), letters.next()) else {
        return SharedString::new();
    };
    let key = Key { letter: letter.to_ascii_lowercase(), shift, option };
    with(|one| one.action(key, Scope::Editor).or_else(|| one.action(key, Scope::App))).unwrap_or_default().into()
}

/// 不必有 App 狀態的部分
pub fn install(window: &AppWindow) {
    window.global::<Keys<'_>>().on_action(|text, shift, option| typed(&text, shift, option));
    fill(window);
}

/// 設定可能換了；跟著換的有提示、選單列（它自己會比對）與網頁元件要轉交的按鍵
pub fn refresh(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    if RECORDING.get() && !listening(&window) {
        stop(gui, &window);
    }
    let found = Bindings::of(&gui.context.borrow().config.shortcuts);
    if with(|now| *now == found) {
        return;
    }
    BINDINGS.set(found);
    fill(&window);
    let combo = |id: &&str| with(|one| one.key(id)).map(|key| (key.letter, key.shift, key.option));
    am_webview::forward(
        ["jump-places", "jump-files", "jump-chats", "pick"].iter().filter_map(combo).collect(),
        ["web-address", "web-reload", "web-back", "web-forward"].iter().filter_map(combo).collect(),
    );
}

/// 還停在快捷鍵那一頁
fn listening(window: &AppWindow) -> bool {
    window.get_page() == settings::PAGE_SETTINGS
        && window.global::<Settings<'_>>().get_section() == SHORTCUTS
        && !window.global::<Keys<'_>>().get_recording().is_empty()
}

fn stop(gui: &Gui, window: &AppWindow) {
    RECORDING.set(false);
    window.global::<Keys<'_>>().set_recording(SharedString::new());
    menus::bar::refresh(gui);
}

/// 開始錄 `id` 的按鍵；同一個再按一次是不錄了
fn record(gui: &Gui, window: &AppWindow, id: &SharedString) {
    let keys = window.global::<Keys<'_>>();
    keys.set_problem(SharedString::new());
    if keys.get_recording() == id.as_str() {
        return stop(gui, window);
    }
    keys.set_recording(id.clone());
    RECORDING.set(true);
    menus::bar::refresh(gui);
}

/// 改好之後重讀設定；沒改成就說明原因，寫在那一列下面，正在錄的可以馬上再按別的
fn change(gui: &Gui, window: &AppWindow, id: &str, outcome: Outcome) {
    let keys = window.global::<Keys<'_>>();
    keys.set_problem_at(id.into());
    match outcome.and_then(|()| settings::reload(gui, window)) {
        Ok(()) => {
            keys.set_problem(SharedString::new());
            stop(gui, window);
        }
        Err(problem) => keys.set_problem(problem.to_string().into()),
    }
}

/// 錄的時候按下的鍵：Esc 是不錄了，其他的拿來當這個動作的快捷鍵
fn recorded(gui: &Gui, window: &AppWindow, event: &KeyEvent) {
    let keys = window.global::<Keys<'_>>();
    let id = keys.get_recording();
    match event.logical_key {
        Pressed::Named(NamedKey::Escape) => return stop(gui, window),
        // 只按了修飾鍵，還在等後面那一個
        Pressed::Named(NamedKey::Shift | NamedKey::Super | NamedKey::Alt | NamedKey::Control | NamedKey::Fn) => return,
        Pressed::Named(_) | Pressed::Character(_) | Pressed::Unidentified(_) | Pressed::Dead(_) => {}
    }
    let held = native::held();
    let found =
        command::typed(event, held).map(|letter| Key { letter, shift: held.shift_key(), option: held.alt_key() });
    match found
        .ok_or_else(|| tr("Hold Cmd and press a letter, a digit or a punctuation mark").to_owned())
        .and_then(Key::checked)
    {
        // 還可以再按一次，不必重新開始
        Err(problem) => {
            keys.set_problem_at(id);
            keys.set_problem(problem.into());
        }
        Ok(key) => {
            let outcome = shortcuts::change(&gui.context.borrow(), &id, To::Key(key));
            change(gui, window, &id, outcome);
        }
    }
}

/// 處理了就回傳真，按鍵不再往下送
pub fn handle(gui: &Weak<Gui>, event: &WindowEvent) -> bool {
    let WindowEvent::KeyboardInput { event, .. } = event else {
        return false;
    };
    if event.state != ElementState::Pressed {
        return false;
    }
    let Some(gui) = gui.upgrade() else {
        return false;
    };
    if let Some(window) = gui.window.upgrade().filter(|_| RECORDING.get()) {
        if listening(&window) {
            recorded(&gui, &window, event);
            return true;
        }
        stop(&gui, &window);
    }
    let held = native::held();
    let Some(letter) = command::typed(event, held).filter(|_| !event.repeat) else {
        return false;
    };
    let key = Key { letter, shift: held.shift_key(), option: held.alt_key() };
    let (app, page) = with(|one| (one.action(key, Scope::App), one.action(key, Scope::Web)));
    match app {
        Some("jump-places") => dialogs::jump::show(&gui, JumpTo::Places),
        Some("jump-files") => dialogs::jump::show(&gui, JumpTo::Files),
        Some("jump-chats") => dialogs::jump::show(&gui, JumpTo::Chats),
        Some("pick") => dialogs::toggle_pick(&gui),
        _ => return page.is_some_and(|id| web::shortcut(&gui, id)),
    }
    true
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let keys = window.global::<Keys<'_>>();
    on!(gui, keys, on_record, |target, shown, id| record(&target, &shown, &id));
    on!(gui, keys, on_clear, |target, shown, id| {
        let outcome = shortcuts::change(&target.context.borrow(), &id, To::Nothing);
        change(&target, &shown, &id, outcome);
    });
    on!(gui, keys, on_reset, |target, shown, id| {
        let outcome = shortcuts::change(&target.context.borrow(), &id, To::Default);
        change(&target, &shown, &id, outcome);
    });
    on!(gui, keys, on_reset_all, |target, shown| {
        let outcome = shortcuts::reset_all(&target.context.borrow());
        change(&target, &shown, "", outcome);
    });
}
