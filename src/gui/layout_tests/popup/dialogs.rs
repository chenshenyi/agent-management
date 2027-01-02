//! 對話框的 Esc：等於按「取消」，下拉選單開著時先關它，做到一半不能關的不關。

use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use i_slint_core::window::WindowInner;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::super::find::{center, click};
use super::super::window;
use crate::gui::dialogs::escape;
use crate::gui::ui::{AppWindow, DialogKind, Dialogs, Web};

const ALL: [DialogKind; 12] = [
    DialogKind::Worktree,
    DialogKind::Removal,
    DialogKind::Prompt,
    DialogKind::Confirm,
    DialogKind::Session,
    DialogKind::Install,
    DialogKind::Choose,
    DialogKind::Clean,
    DialogKind::Cookies,
    DialogKind::Context,
    DialogKind::Aside,
    DialogKind::Branch,
];

fn settle() {
    mock_elapsed_time(Duration::from_millis(50));
}

/// 跟視窗收到按鍵一樣：先問 `escape`，沒用掉才給 Slint
fn press_escape(window: &AppWindow) {
    if !escape(window) {
        window.window().dispatch_event(WindowEvent::KeyPressed { text: Key::Escape.into() });
    }
    settle();
}

/// 「取消」（有的寫「關閉」）按不按得下去
fn cancels(window: &AppWindow) -> bool {
    let button = ElementHandle::find_by_element_type_name(window, "CancelButton").next().unwrap();
    button.accessible_enabled().unwrap_or(true)
}

#[test]
fn escape_does_what_cancel_does_even_while_working() {
    let window = window();
    let dialogs = window.global::<Dialogs<'_>>();
    for busy in [false, true] {
        dialogs.set_busy(busy);
        for kind in ALL {
            dialogs.set_kind(kind);
            settle();
            let allowed = cancels(&window);
            press_escape(&window);
            assert_eq!(dialogs.get_kind() == DialogKind::None, allowed, "{kind:?}, busy: {busy}");
        }
    }
    dialogs.set_kind(DialogKind::None);
    assert!(!escape(&window));
}

#[test]
fn escape_closes_an_open_list_before_the_dialog() {
    let window = window();
    let dialogs = window.global::<Dialogs<'_>>();
    dialogs.set_bases(ModelRc::new(VecModel::from(vec!["main".into(), "next".into()])));
    dialogs.set_kind(DialogKind::Worktree);
    settle();
    let list = ElementHandle::find_by_element_type_name(&window, "Select").last().unwrap();
    // 第一下就要打開，不是只拿到焦點
    click(&window, center(&list));
    settle();
    let listed = || WindowInner::from_pub(window.window()).active_popups().len();
    assert_eq!(listed(), 1);
    press_escape(&window);
    assert_eq!((listed(), dialogs.get_kind()), (0, DialogKind::Worktree));
    press_escape(&window);
    assert_eq!(dialogs.get_kind(), DialogKind::None);
}

/// 確認對話框不搶焦點：取消之後接著打的字還是進原來的輸入框
#[test]
fn typing_goes_on_where_it_was_after_escape() {
    let window = window();
    let web = window.global::<Web<'_>>();
    let dialogs = window.global::<Dialogs<'_>>();
    let press = |key: &str| window.window().dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    web.set_current("a".into());
    settle();
    press("a");
    dialogs.set_kind(DialogKind::Confirm);
    settle();
    press_escape(&window);
    assert_eq!(dialogs.get_kind(), DialogKind::None);
    press("b");
    settle();
    assert_eq!(web.get_address(), "ab");
}
