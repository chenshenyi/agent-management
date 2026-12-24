//! 開在終端機的 session 回到這裡：只有同一個 session 從終端機回來才算，回來就能直接打字。

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle as _, ModelRc, VecModel};

use crate::gui::layout_tests::find::{center, click, named, press};
use crate::gui::layout_tests::window;
use crate::gui::ui::{AppWindow, Detail, QueuedMessage};

fn show(window: &AppWindow, id: &str, in_terminal: bool) {
    window.set_detail(Detail { id: id.into(), in_terminal, ..Detail::default() });
    // `changed` 在下一輪才執行
    mock_elapsed_time(Duration::from_millis(20));
}

#[test]
fn only_the_same_session_coming_back_counts() {
    let window = window();
    let returned = Rc::new(Cell::new(0));
    let count = Rc::clone(&returned);
    window.on_returned(move || count.set(count.get() + 1));
    for (id, in_terminal, expected) in [
        ("a", false, 0),
        ("a", true, 0),
        // 換去看別的，再換回來時已經不在終端機
        ("b", false, 0),
        ("a", false, 0),
        ("a", true, 0),
        ("a", false, 1),
        ("b", true, 1),
        ("c", true, 1),
        ("c", false, 2),
    ] {
        show(&window, id, in_terminal);
        assert_eq!(returned.get(), expected, "{id} {in_terminal}");
    }
}

#[test]
fn the_reply_box_takes_typing_right_after_coming_back() {
    let window = window();
    let shown = window.as_weak();
    window.on_returned(move || shown.unwrap().invoke_focus_reply());
    show(&window, "a", true);
    assert_eq!(named(&window, "ActionButton", "End it and go on here").len(), 1);
    show(&window, "a", false);
    assert_eq!(named(&window, "ActionButton", "End it and go on here").len(), 0);
    window.window().dispatch_event(WindowEvent::KeyPressed { text: "x".into() });
    let sent = Rc::new(Cell::new(false));
    let seen = Rc::clone(&sent);
    window.on_send(move |text| seen.set(text == "x"));
    window.window().dispatch_event(WindowEvent::KeyPressed { text: Key::Shift.into() });
    window.window().dispatch_event(WindowEvent::KeyPressed { text: Key::Return.into() });
    assert!(sent.get(), "打的字進了輸入框");
}

#[test]
fn a_cut_off_turn_offers_to_continue() {
    let window = window();
    for cut in [true, false] {
        window.set_detail(Detail { id: "a".into(), cut, ..Detail::default() });
        assert_eq!(named(&window, "ActionButton", "Pick up where it left off").len(), usize::from(cut));
    }
}

#[test]
fn a_held_queue_is_only_sent_with_the_button() {
    let window = window();
    let released = Rc::new(Cell::new(0));
    let count = Rc::clone(&released);
    window.on_release_queue(move || count.set(count.get() + 1));
    show(&window, "a", false);
    assert_eq!(named(&window, "ActionButton", "Send in this order").len(), 0);
    window.set_detail(Detail { id: "a".into(), queue_held: true, ..Detail::default() });
    press(&window, "Send in this order");
    assert_eq!(released.get(), 1);
    // 輸入框空著時，送出鈕只有沒暫停時才接著送排隊的
    let sent = Rc::new(Cell::new(0));
    let seen = Rc::clone(&sent);
    window.on_send(move |_| seen.set(seen.get() + 1));
    for (queue_held, expected) in [(true, 0), (false, 1)] {
        let queued = ModelRc::new(VecModel::from(vec![QueuedMessage::default()]));
        window.set_detail(Detail { id: "a".into(), queue_held, queued, ..Detail::default() });
        let place = ElementHandle::find_by_element_id(&window, "DetailPane::send-touch").next().unwrap();
        click(&window, center(&place));
        assert_eq!(sent.get(), expected, "held: {queue_held}");
    }
}
