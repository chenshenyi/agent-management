//! 網頁那一頁：留給網頁元件的地方有報出來，工具列按鈕都在它上面，不會被蓋住。

use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::ComponentHandle as _;

use super::{HIT, window};
use crate::gui::ui::{DialogKind, Dialogs, Features, Web};

#[test]
fn the_toolbar_stays_clear_of_the_native_page() {
    let window = window();
    let web = window.global::<Web<'_>>();
    web.set_opened(true);
    window.set_page(5);
    // 讓 `changed` 跑一輪
    mock_elapsed_time(Duration::from_millis(50));
    let (top, height) = (web.get_top(), web.get_height());
    assert!(web.get_left() > 0.0 && web.get_width() > 200.0 && height > 200.0, "{top} {height}");
    for label in ["Back", "Forward", "Reload", "Open in browser", "More", "Close web page"] {
        let button = ElementHandle::find_by_accessible_label(&window, label).next().unwrap();
        let bottom = button.absolute_position().y + button.size().height;
        assert!(bottom <= top && button.size().height >= HIT, "{label}: {bottom} / {top}");
    }
    let star = "Bookmark this page in the selected folder";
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
    window.global::<Web<'_>>().set_denied(true);
    assert!(shown("Open System Settings"));
}
