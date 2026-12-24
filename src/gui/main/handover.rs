//! 終端機與這裡之間的交接：結束終端機在這裡接手、接著做被切斷的那一輪。

use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use slint::ComponentHandle as _;
use slint::winit_030::winit::event::WindowEvent;

use super::super::Gui;
use super::super::dialogs::trust;
use super::super::ui::{AppWindow, DialogKind, Dialogs};
use super::events::{announce, with_session};
use crate::actions::session::{carry, open};
use am_core::locale::tr;

/// 多久之內按過鍵算正在打字
const TYPING: Duration = Duration::from_secs(3);

/// 要不要把游標放進輸入框。`visible` 是看得到輸入框（在 session 頁、沒有對話框），`asked` 是使用者按了接手，
/// `idle` 是多久沒在這個視窗按鍵。視窗有沒有焦點不算數：關掉終端機後多半馬上就切回來了
fn should_focus(visible: bool, asked: bool, idle: Option<Duration>) -> bool {
    visible && (asked || idle.is_none_or(|idle| idle >= TYPING))
}

fn focus(gui: &Gui, asked: bool) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let visible = window.get_page() == 0 && window.global::<Dialogs<'_>>().get_kind() == DialogKind::None;
    if should_focus(visible, asked, gui.typed.get().map(|at| at.elapsed())) {
        window.invoke_focus_reply();
    }
}

/// 開在終端機的 session 可以在這裡用了：回到最新一問，游標放進輸入框
fn returned(gui: &Gui) {
    gui.turns.go(None);
    focus(gui, gui.taking_over.replace(false));
}

fn take_over(gui: &Gui) {
    with_session(gui, tr("Ending the terminal…"), open::stop, |done, ()| {
        // 畫面可能還沒跟上，那時輸入框是停用的；跟上時（`returned`）再放游標
        let behind = done.window.upgrade().is_some_and(|window| window.get_detail().in_terminal);
        done.taking_over.set(behind);
        if !behind {
            focus(done, true);
        }
    });
}

/// 記下在這個視窗打字的時間
pub fn note_typing(gui: &Weak<Gui>, event: &WindowEvent) {
    if let (WindowEvent::KeyboardInput { .. }, Some(gui)) = (event, gui.upgrade()) {
        gui.typed.set(Some(Instant::now()));
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let continuing = Rc::clone(gui);
    window.on_carry_on(move || {
        trust::with_session(&continuing, tr("Sending…"), carry::on, announce);
    });
    let taking = Rc::clone(gui);
    window.on_take_over(move || take_over(&taking));
    let watching = Rc::clone(gui);
    window.on_returned(move || returned(&watching));
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::should_focus;

    #[test]
    fn the_cursor_moves_unless_it_would_interrupt() {
        let ago = |seconds| Some(Duration::from_secs(seconds));
        let cases = [
            // 剛切回 App，還沒打字
            ((true, false, None), true),
            ((true, false, ago(60)), true),
            ((true, false, ago(1)), false),
            ((true, true, ago(1)), true),
            // 看不到輸入框時，按了接手也不搶
            ((false, true, None), false),
            ((false, false, ago(60)), false),
        ];
        for ((visible, asked, idle), expected) in cases {
            assert_eq!(should_focus(visible, asked, idle), expected, "{visible} {asked} {idle:?}");
        }
    }
}
