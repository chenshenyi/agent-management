//! 各分頁共用的檔案與資料夾列：列高、圖示對齊、區段標題的數量與導引線。

use am_plugin::{Response, TabRow};
use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, Model as _};

use super::{give, shown};
use crate::gui::layout_tests::window;
use crate::gui::ui::Inspector;

/// 區段標題、併起來的資料夾、裡面的一個資料夾與兩個檔案、平行列出的一個檔案
fn rows() -> Vec<TabRow> {
    let title = TabRow {
        text: "Changes".to_owned(),
        detail: "3".to_owned(),
        strong: true,
        expanded: Some(true),
        ..TabRow::default()
    };
    let folder = TabRow {
        text: "packages/web-client/src/components".to_owned(),
        depth: 1,
        expanded: Some(true),
        icon: "folder".to_owned(),
        ..TabRow::default()
    };
    let file = |name: &str, checked: Option<bool>| TabRow {
        text: name.to_owned(),
        detail: "M".to_owned(),
        depth: 2,
        leaf: true,
        checked,
        icon: "file-rust".to_owned(),
        ..TabRow::default()
    };
    let inside = TabRow {
        text: "inner".to_owned(),
        depth: 2,
        expanded: Some(false),
        icon: "folder".to_owned(),
        ..TabRow::default()
    };
    let flat = TabRow {
        text: "Cart.java".to_owned(),
        folder: "src/main/java".to_owned(),
        icon: "file".to_owned(),
        ..TabRow::default()
    };
    vec![title, folder, inside, file("checked.rs", Some(true)), file("plain.rs", None), flat]
}

#[test]
fn files_and_folders_line_up_and_are_as_high_with_or_without_a_check_box() {
    let window = window();
    let page = window.global::<Inspector<'_>>();
    page.set_right_open(true);
    page.set_right_width(304.0);
    page.set_root("/".into());
    page.set_external_tab("git".into());
    give(&window, &mut Response { rows: rows(), ..Response::default() });

    let place = |label: &str| {
        let found = ElementHandle::find_by_accessible_label(&window, label).next();
        let found = found.unwrap_or_else(|| panic!("no {label}"));
        let (at, size) = (found.absolute_position(), found.size());
        (at.x, at.y, size.width, size.height)
    };
    // 平行列出的列，名稱帶著資料夾
    let labels = ["packages/web-client/src/components", "inner", "plain.rs", "src/main/java/Cart.java"];
    let heights = labels.map(|label| place(label).3);
    assert!(heights.iter().all(|one| (one - heights[0]).abs() < 0.5), "{heights:?}");

    // 同一層的資料夾與檔案，圖示在同一欄
    let icons: Vec<f32> =
        ElementHandle::find_by_element_type_name(&window, "RowIcon").map(|one| one.absolute_position().x).collect();
    let [_, inner, checked, plain, _] = icons[..] else { panic!("{icons:?}") };
    assert!((inner - plain).abs() < 0.5, "{icons:?}");
    assert!(checked > plain, "{icons:?}");

    // 區段標題的數量接在名稱後面，不靠到最右邊
    let (name, count) = (place("Changes"), place("3"));
    assert!(count.0 < name.0 + name.2 / 2.0, "{name:?} {count:?}");

    // 外部 extension 只給縮排、箭頭與圖示，也畫得出導引線
    let drawn: Vec<(i32, i32, bool)> =
        shown(&window).rows.iter().map(|one| (one.guide_root, one.guide_depth, one.last)).collect();
    assert_eq!(drawn[1..5], [(1, 0, false), (1, 1, false), (1, 1, false), (1, 1, true)], "{drawn:?}");
    assert_eq!((drawn[0].1, drawn[5].1), (0, 0), "{drawn:?}");
}
