//! 把檔案從 Finder 拖進視窗就附加到輸入區。
//! Slint 沒有檔案拖放事件，這裡接 winit 的 `DroppedFile`（macOS 上 winit 本來就會發）；
//! 開著「開啟 session」對話框，或選到 session 時才收，其他時候忽略。

use std::rc::{Rc, Weak};

use slint::ComponentHandle as _;
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor as _};

use super::Gui;
use super::ui::{AppWindow, DialogKind, Dialogs};

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let gui: Weak<Gui> = Rc::downgrade(gui);
    window.window().on_winit_window_event(move |_, event| {
        if let WindowEvent::DroppedFile(path) = event
            && let Some(gui) = gui.upgrade()
            && let Some(shown) = gui.window.upgrade()
            && accepts(&shown)
            && path.is_file()
        {
            {
                let mut found = gui.attachments.borrow_mut();
                if !found.contains(path) {
                    found.push(path.clone());
                }
            }
            gui.show_attachments();
        }
        EventResult::Propagate
    });
}

/// 輸入區現在看得到
fn accepts(window: &AppWindow) -> bool {
    window.global::<Dialogs<'_>>().get_kind() == DialogKind::Session
        || (window.get_page() == 0 && !window.get_detail().id.is_empty())
}
