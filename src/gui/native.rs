//! winit 的視窗事件入口。Slint 一個視窗只留一個事件過濾器（後註冊的會蓋掉前面的），所以全部集中在這裡轉給各功能。

use std::rc::Rc;

use slint::ComponentHandle as _;
use slint::winit_030::{EventResult, WinitWindowAccessor as _};

use super::main::handover;
use super::ui::AppWindow;
use super::{Gui, dialogs, drop, web};

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    am_ime::install_later(window);
    let gui = Rc::downgrade(gui);
    window.window().on_winit_window_event(move |slint_window, event| {
        handover::note_typing(&gui, event);
        drop::handle(&gui, event);
        dialogs::handle_pick(&gui, event);
        if dialogs::jump::handle(&gui, event) {
            return EventResult::PreventDefault;
        }
        if web::handle(&gui, event) {
            return EventResult::PreventDefault;
        }
        am_ime::filter(slint_window, event)
    });
}
