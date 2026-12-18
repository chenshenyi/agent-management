//! winit 的視窗事件入口。Slint 一個視窗只留一個事件過濾器（後註冊的會蓋掉前面的），所以全部集中在這裡轉給各功能。
//!
//! Cmd 組合鍵在這裡用**實體鍵碼**判斷（V 鍵就是 V 鍵，不管輸入法送來的字是「v」還是注音的「ㄒ」），
//! 直接交給 `Edit.act`；選單的快捷鍵比對字元，注音作用中時對不上，所以不走它。

use std::cell::Cell;
use std::rc::{Rc, Weak};

use slint::ComponentHandle as _;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{KeyCode, PhysicalKey};
use slint::winit_030::{EventResult, WinitWindowAccessor as _};

use super::ui::{AppWindow, Edit};
use super::{Gui, drop, ime};

/// 目前按著的修飾鍵（winit 的 `ModifiersChanged` 才會告訴我們）
#[derive(Clone, Copy, Default)]
struct Held {
    command: bool,
    shift: bool,
}

/// Cmd 組合鍵對應的編輯動作；沒有 Cmd 或不是這幾個鍵就不處理
fn edit_action(code: KeyCode, held: Held) -> Option<&'static str> {
    if !held.command {
        None
    } else if code == KeyCode::KeyV {
        Some("paste")
    } else if code == KeyCode::KeyC {
        Some("copy")
    } else if code == KeyCode::KeyX {
        Some("cut")
    } else if code == KeyCode::KeyA {
        Some("select-all")
    } else if code == KeyCode::KeyZ {
        Some(if held.shift { "redo" } else { "undo" })
    } else {
        None
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    ime::install_later(window);
    let gui = Rc::downgrade(gui);
    let held = Cell::new(Held::default());
    window.window().on_winit_window_event(move |slint_window, event| {
        if let WindowEvent::ModifiersChanged(modifiers) = event {
            let state = modifiers.state();
            held.set(Held { command: state.super_key(), shift: state.shift_key() });
        }
        drop::handle(&gui, event);
        if let Some(outcome) = command_key(&gui, &held, event) {
            return outcome;
        }
        ime::filter(slint_window, event)
    });
}

/// Cmd 組合鍵按下時交給 `Edit.act`，並攔下事件（不讓選單或輸入框再處理一次）
fn command_key(gui: &Weak<Gui>, held: &Cell<Held>, event: &WindowEvent) -> Option<EventResult> {
    let WindowEvent::KeyboardInput { event: key, .. } = event else {
        return None;
    };
    if key.state != ElementState::Pressed || key.repeat {
        return None;
    }
    let PhysicalKey::Code(code) = key.physical_key else {
        return None;
    };
    let action = edit_action(code, held.get())?;
    let shown = gui.upgrade()?.window.upgrade()?;
    shown.global::<Edit<'_>>().invoke_act(action.into());
    Some(EventResult::PreventDefault)
}

#[cfg(test)]
mod tests {
    use slint::winit_030::winit::keyboard::KeyCode;

    use super::{Held, edit_action};

    #[test]
    fn command_letters_map_by_physical_key_only() {
        let cmd = Held { command: true, shift: false };
        assert_eq!(edit_action(KeyCode::KeyV, cmd), Some("paste"));
        assert_eq!(edit_action(KeyCode::KeyZ, Held { command: true, shift: true }), Some("redo"));
        assert_eq!(edit_action(KeyCode::KeyZ, cmd), Some("undo"));
        assert_eq!(edit_action(KeyCode::KeyV, Held::default()), None, "沒按 Cmd 的 V 是打字");
        assert_eq!(edit_action(KeyCode::KeyQ, cmd), None);
    }
}
