//! 網頁那一頁：留給網頁元件的地方有報出來，工具列按鈕都在它上面，不會被蓋住。

use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::ComponentHandle as _;
use slint::platform::WindowEvent;

use super::{HIT, window};
use crate::gui::ui::{DialogKind, Dialogs, Features, Web};

#[test]
fn the_toolbar_stays_clear_of_the_native_page() {
    let window = window();
    let web = window.global::<Web<'_>>();
    web.set_opened(true);
    web.set_current("a".into());
    // 讓 `changed` 跑一輪
    mock_elapsed_time(Duration::from_millis(50));
    let (top, height) = (web.get_top(), web.get_height());
    assert!(web.get_left() > 0.0 && web.get_width() > 200.0 && height > 200.0, "{top} {height}");
    for label in ["Back", "Forward", "Reload", "Open in browser", "More", "Close web page"] {
        let button = ElementHandle::find_by_accessible_label(&window, label).next().unwrap();
        let bottom = button.absolute_position().y + button.size().height;
        assert!(bottom <= top && button.size().height >= HIT, "{label}: {bottom} / {top}");
    }
    let star = "Bookmark this page in its folder";
    assert_eq!(ElementHandle::find_by_accessible_label(&window, star).count(), 1);
    window.global::<Features<'_>>().set_bookmarks(false);
    assert_eq!(ElementHandle::find_by_accessible_label(&window, star).count(), 0);
}

#[test]
fn the_import_dialog_offers_the_settings_only_when_refused() {
    let window = window();
    window.global::<Dialogs<'_>>().set_kind(DialogKind::Cookies);
    let shown = |label: &str| ElementHandle::find_by_accessible_label(&window, label).next().is_some();
    assert!(shown("Import") && !shown("Open System Settings"));
    assert!(!shown("Copy folder path"));
    window.global::<Web<'_>>().set_denied(true);
    assert!(shown("Open System Settings") && shown("Copy folder path"));
}

/// 網站留空是匯入全部，所以打的字一定要進對話框，不能跑到後面的網址列
#[test]
fn typing_goes_to_the_dialog_not_the_address_behind_it() {
    let window = window();
    let web = window.global::<Web<'_>>();
    web.set_current("a".into());
    let settle = || mock_elapsed_time(Duration::from_millis(50));
    let press = |key: &str| window.window().dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    settle();
    press("a");
    assert_eq!((web.get_address().as_str(), web.get_sites().as_str()), ("a", ""), "an empty page waits for an address");
    window.global::<Dialogs<'_>>().set_kind(DialogKind::Cookies);
    settle();
    press("b");
    settle();
    assert_eq!((web.get_typing(), web.get_sites().as_str()), (false, "b"));
}
