//! 設定頁的每一項：控制項左緣與寬度一致、窄的時候換到說明下面、長的說明先收成一行。

use i_slint_backend_testing::ElementHandle;
use slint::platform::update_timers_and_animations;
use slint::{ComponentHandle as _, LogicalSize, ModelRc, SharedString, VecModel};

use crate::gui::layout_tests::window;
use crate::gui::settings::folder::parts;
use crate::gui::ui::{AppWindow, Inspector, PageRow, SettingRow, Settings};

fn page(across: f32, rows: Vec<SettingRow>) -> AppWindow {
    let window = window();
    window.window().set_size(LogicalSize::new(across, 800.0));
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("run".into());
    settings.set_parts(ModelRc::new(VecModel::from(parts())));
    settings.set_rows(ModelRc::new(VecModel::from(rows)));
    update_timers_and_animations();
    window
}

fn row(key: &str, kind: i32, help: &str) -> SettingRow {
    let words = || ModelRc::new(VecModel::from(vec![SharedString::from("Wait for my answer")]));
    SettingRow {
        key: key.into(),
        label: key.into(),
        help: help.into(),
        kind,
        part: "model".into(),
        names: words(),
        is_default: true,
        ..SettingRow::default()
    }
}

fn lines(window: &AppWindow) -> Vec<ElementHandle> {
    ElementHandle::find_by_element_type_name(window, "SettingLine").collect()
}

/// 每一列露出的那個控制項的左緣、寬度，與它在那一列裡多低
fn controls(window: &AppWindow) -> Vec<(f32, f32, f32)> {
    let shown = |line: &ElementHandle| {
        let mut all = ["TextField", "TextArea", "Select"]
            .iter()
            .flat_map(|kind| line.query_descendants().match_type_name(*kind).find_all());
        let one = all.find(|one| one.size().height > 0.0).unwrap();
        let top = one.absolute_position().y - line.absolute_position().y;
        (one.absolute_position().x, one.size().width, top)
    };
    lines(window).iter().map(shown).collect()
}

#[test]
fn controls_share_an_edge_and_move_under_the_words_when_narrow() {
    let rows = || vec![row("a", 0, "Short"), row("b", 1, "Short"), row("c", 2, "Short")];
    let window = page(1600.0, rows());
    window.global::<Inspector<'_>>().set_right_width(420.0);
    for (across, narrow) in [(1600.0, false), (1000.0, true)] {
        window.window().set_size(LogicalSize::new(across, 800.0));
        update_timers_and_animations();
        let found = controls(&window);
        assert_eq!(found.len(), 3);
        let same = |one: &(f32, f32, f32)| (one.0 - found[0].0).abs() < 0.5 && (one.1 - found[0].1).abs() < 0.5;
        assert!(found.iter().all(same), "{across}: {found:?}");
        assert_eq!(found[1].2 > 40.0, narrow, "{across}: {found:?}");
    }
}

#[test]
fn a_long_description_is_one_line_until_asked_for() {
    let help = "A long explanation of what this setting does. ".repeat(8);
    let window = page(1600.0, vec![row("a", 0, &help), row("b", 0, "Short")]);
    let height = || lines(&window)[0].size().height;
    let more = |label: &str| ElementHandle::find_by_accessible_label(&window, label).collect::<Vec<_>>();
    let closed = height();
    assert_eq!(more("More").len(), 1);
    assert!(closed < lines(&window)[1].size().height + 24.0, "{closed}");
    more("More")[0].invoke_accessible_default_action();
    update_timers_and_animations();
    assert!(height() > closed + 20.0, "{} {closed}", height());
    assert_eq!(more("Less").len(), 1);
}

#[test]
fn only_what_is_set_in_the_folder_is_marked() {
    let own = SettingRow { own: true, source: "shop".into(), ..row("a", 0, "Short") };
    let window = page(1600.0, vec![own, row("b", 0, "Short")]);
    window.global::<Settings<'_>>().set_folder("/shop".into());
    update_timers_and_animations();
    let heights: Vec<f32> = lines(&window).iter().map(|one| one.size().height).collect();
    assert!(heights[0] > heights[1], "{heights:?}");
}

/// 右側的設定分頁跟右側欄的列一樣高
#[test]
fn the_pages_are_listed_with_the_same_row_height_as_the_sidebar() {
    let window = page(1280.0, Vec::new());
    let entry = |id: &str, header| PageRow { id: id.into(), title: id.into(), header, ..PageRow::default() };
    let pages = vec![entry("agent", true), entry("run", false)];
    window.global::<Settings<'_>>().set_pages(ModelRc::new(VecModel::from(pages)));
    update_timers_and_animations();
    let rows: Vec<f32> =
        ElementHandle::find_by_element_type_name(&window, "NavRow").map(|one| one.size().height).collect();
    assert_eq!(rows, [26.0, 26.0]);
}

/// 量說明長度用的字不能把列撐寬，否則整頁會橫向捲動
#[test]
fn a_long_description_does_not_widen_the_page() {
    let window = page(1000.0, vec![row("a", 0, "Short")]);
    let width = || lines(&window)[0].size().width;
    let short = width();
    let help = "A long explanation of what this setting does. ".repeat(8);
    window.global::<Settings<'_>>().set_rows(ModelRc::new(VecModel::from(vec![row("a", 0, &help)])));
    update_timers_and_animations();
    assert!((width() - short).abs() < 0.5, "{} {short}", width());
}

/// 整句的長度不到兩行寬，斷行後卻要三行的也收起來
#[test]
fn a_description_that_wraps_to_three_lines_is_folded_too() {
    let help = ["abcdefghijklmnopqrstuvwx"; 3].join(" ");
    let window = page(1600.0, vec![row("a", 0, &help)]);
    assert_eq!(ElementHandle::find_by_accessible_label(&window, "More").count(), 1);
}
