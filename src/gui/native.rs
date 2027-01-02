//! winit 的視窗事件入口。Slint 一個視窗只留一個事件過濾器（後註冊的會蓋掉前面的），所以全部集中在這裡轉給各功能。

use std::cell::Cell;
use std::rc::Rc;

use am_ime::command;
use slint::ComponentHandle as _;
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::winit::keyboard::{Key, ModifiersState, NamedKey};
use slint::winit_030::{EventResult, WinitWindowAccessor as _};

use super::addons::tab::order;
use super::main::handover;
use super::ui::AppWindow;
use super::{Gui, dialogs, drop, refer, web};

thread_local! {
    /// 目前按著的修飾鍵（winit 的鍵盤事件不帶，要自己記）
    static MODIFIERS: Cell<ModifiersState> = const { Cell::new(ModifiersState::empty()) };
}

/// 現在按著的修飾鍵
pub fn held() -> ModifiersState {
    MODIFIERS.with(Cell::get)
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    am_ime::install_later(window);
    let gui = Rc::downgrade(gui);
    window.window().on_winit_window_event(move |slint_window, event| {
        if let WindowEvent::ModifiersChanged(modifiers) = event {
            MODIFIERS.with(|held| held.set(modifiers.state()));
        }
        handover::note_typing(&gui, event);
        drop::handle(&gui, event);
        if dialogs::handle_pick(&gui, event) {
            return EventResult::PreventDefault;
        }
        if dialogs::jump::handle(&gui, event) {
            return EventResult::PreventDefault;
        }
        if web::handle(&gui, event) {
            return EventResult::PreventDefault;
        }
        if let WindowEvent::KeyboardInput { event: key, .. } = event
            && key.state.is_pressed()
            && key.logical_key == Key::Named(NamedKey::Escape)
            && gui
                .upgrade()
                .and_then(|gui| gui.window.upgrade())
                .is_some_and(|shown| refer::escape(&shown) || order::let_go(&shown) || dialogs::escape(&shown))
        {
            return EventResult::PreventDefault;
        }
        // 有的鍵盤配置按住 Cmd 會換排列：畫面的輸入框與快捷鍵收到的要是換過的字母
        if command::filter(slint_window, event, held()) == EventResult::PreventDefault {
            return EventResult::PreventDefault;
        }
        am_ime::filter(slint_window, event)
    });
}
