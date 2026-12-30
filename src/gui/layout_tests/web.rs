//! 網頁與終端機那一頁：留給原生元件的地方有報出來，工具列按鈕都在它上面，不會被蓋住。

use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::WindowEvent;
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::{HIT, window};
use crate::gui::ui::{DialogKind, Dialogs, Terminal, Web, WebExtra};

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
    // extension 加的按鈕
    let star = "Bookmark this page in its folder";
    assert_eq!(ElementHandle::find_by_accessible_label(&window, star).count(), 0);
    let extra = WebExtra { name: "bookmarks/add".into(), title: star.into(), icon: "bookmark".into() };
    web.set_extras(ModelRc::new(VecModel::from(vec![extra])));
    let button = ElementHandle::find_by_accessible_label(&window, star).next().unwrap();
    assert!(button.absolute_position().y + button.size().height <= top && button.size().height >= HIT);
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
    settle();
    assert_eq!((web.get_typing(), web.get_address().as_str()), (true, "a"), "an empty page waits for an address");
    assert_eq!(web.get_sites(), "");
    window.global::<Dialogs<'_>>().set_kind(DialogKind::Cookies);
    settle();
    press("b");
    settle();
    assert_eq!((web.get_typing(), web.get_sites().as_str()), (false, "b"));
}

/// 換頁時畫面不會重做；還以為在打字，載入後的網址就放不上去，以為沒在打字，打的字會被蓋掉
#[test]
fn the_address_knows_whether_someone_is_typing_after_switching_pages() {
    let window = window();
    let web = window.global::<Web<'_>>();
    let settle = || mock_elapsed_time(Duration::from_millis(50));
    let press = |key: &str| window.window().dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    web.set_current("a".into());
    settle();
    assert!(web.get_typing());
    web.set_address("https://example.com/".into());
    web.set_opened(true);
    web.set_current("b".into());
    settle();
    press("x");
    assert_eq!((web.get_typing(), web.get_address().as_str()), (false, "https://example.com/"));
    web.set_focus_address(1);
    settle();
    assert!(web.get_typing());
    // 換到 session 再回來，也不是在打字
    web.set_current("".into());
    settle();
    web.set_current("b".into());
    settle();
    assert!(!web.get_typing());
}

#[test]
fn the_buttons_of_a_terminal_stay_clear_of_it() {
    let window = window();
    let page = window.global::<Terminal<'_>>();
    page.set_current("a".into());
    // 讓 `changed` 跑一輪
    mock_elapsed_time(Duration::from_millis(50));
    let (top, height) = (page.get_top(), page.get_height());
    assert!(page.get_left() > 0.0 && page.get_width() > 200.0 && height > 200.0, "{top} {height}");
    for label in ["New terminal in this folder", "Open this folder in the terminal app", "Close terminal"] {
        let button = ElementHandle::find_by_accessible_label(&window, label).next().unwrap();
        let bottom = button.absolute_position().y + button.size().height;
        assert!(bottom <= top && button.size().height >= HIT, "{label}: {bottom} / {top}");
    }
}
