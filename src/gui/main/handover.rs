//! 終端機與這裡之間的交接：結束終端機在這裡接手、接著做被切斷的那一輪。

use std::rc::Rc;

use slint::ComponentHandle as _;
use slint::winit_030::WinitWindowAccessor as _;
use slint::winit_030::winit::window::Window;

use super::super::Gui;
use super::super::ui::AppWindow;
use super::events::{announce, with_session};
use crate::actions::session;
use crate::actions::session::open;
use am_core::locale::tr;

/// 開在終端機的 session 可以在這裡用了：回到最新一問，游標放進輸入框。
/// 使用者正在這個視窗裡做別的事時不搶游標，除非就是他按的
fn returned(gui: &Gui) {
    let asked = gui.taking_over.replace(false);
    gui.turns.go(None);
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let busy_here = window.window().with_winit_window(Window::has_focus).unwrap_or_default();
    if asked || !busy_here {
        window.invoke_focus_reply();
    }
}

fn take_over(gui: &Gui) {
    with_session(gui, tr("Ending the terminal…"), open::stop, |done, ()| {
        // 畫面可能還沒跟上，那時輸入框是停用的；跟上時（`returned`）再放游標
        if let Some(window) = done.window.upgrade() {
            done.taking_over.set(window.get_detail().in_terminal);
            window.invoke_focus_reply();
        }
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let continuing = Rc::clone(gui);
    window.on_carry_on(move || {
        with_session(&continuing, tr("Sending…"), session::carry_on, announce);
    });
    let taking = Rc::clone(gui);
    window.on_take_over(move || take_over(&taking));
    let watching = Rc::clone(gui);
    window.on_returned(move || returned(&watching));
}
