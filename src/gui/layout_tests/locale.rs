//! 語系換掉時畫面上的字馬上跟著換。

use am_core::locale::{Catalog, activate};
use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, Model as _};

use super::super::locale;
use super::super::ui::Settings;
use super::pane::{fields, shown};
use super::window;

/// 換語系會影響整個行程；只翻一個別的測試都不看的詞，才能跟它們同時跑
#[test]
fn text_on_screen_follows_the_language() {
    let window = window();
    locale::install().unwrap();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("theme".into());
    settings.set_waiting("x".into());
    let count = |label: &str| ElementHandle::find_by_accessible_label(&window, label).count();
    let before = count("Restart");
    assert!(before > 0);
    activate(Some(Catalog::new("xx", [("Restart".to_owned(), "重新啟動".to_owned())])));
    locale::update();
    assert_eq!((count("重新啟動"), count("Restart")), (before, 0));
    activate(None);
    locale::update();
    assert_eq!((count("重新啟動"), count("Restart")), (0, before));
}

/// 右側欄的欄位平常留著打到一半的字；換語系時提示文字要換，字不能不見
#[test]
fn a_field_changes_its_placeholder_and_keeps_what_was_typed() {
    let window = window();
    let field = |placeholder: &str| {
        vec![am_plugin::Field { id: "message".to_owned(), placeholder: placeholder.to_owned(), ..Default::default() }]
    };
    assert!(fields(&window, field("Commit message"), Vec::new(), true));
    let mut typed = shown(&window).fields.row_data(0).unwrap();
    typed.text = "半句".into();
    shown(&window).fields.set_row_data(0, typed);
    assert!(!fields(&window, field("commit 訊息"), Vec::new(), false));
    let now = shown(&window).fields.row_data(0).unwrap();
    assert_eq!((now.placeholder.as_str(), now.text.as_str()), ("commit 訊息", "半句"));
}
