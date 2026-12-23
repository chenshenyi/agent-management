//! 設定頁與它的入口。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{Color, ComponentHandle as _, LogicalPosition, LogicalSize, Model as _, ModelRc, SharedString, VecModel};

use super::{HIT, window};
use crate::gui::settings::folder::parts;
use crate::gui::ui::{HitRow, Inspector, MarketRow, OfferRow, PageRow, PluginRow, SettingRow, Settings, ThemeRow};
use crate::model::settings::{GROUPS, PLUGIN_GROUP, SHORTCUTS};

#[test]
fn ticking_a_plugin_row_does_not_open_it_and_survives_counting() {
    let window = window();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("core".into());
    let row = |id: &str| PluginRow { id: id.into(), title: id.into(), removable: true, ..PluginRow::default() };
    settings.set_plugins(ModelRc::new(VecModel::from(vec![row("a"), row("b")])));
    let ticked = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&ticked);
    settings.on_pick(move |id, on| seen.borrow_mut().push((id.to_string(), on)));
    let boxes: Vec<_> = ElementHandle::find_by_accessible_label(&window, "Select a").collect();
    assert_eq!(boxes.len(), 1);
    for one in boxes {
        one.invoke_accessible_default_action();
    }
    assert_eq!(*ticked.borrow(), [("a".to_owned(), true)]);
}

#[test]
fn only_an_installed_offer_can_be_uninstalled() {
    let window = window();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("highlight".into());
    let offer = |name: &str, installed| OfferRow { name: name.into(), installed, ..OfferRow::default() };
    settings.set_offers(ModelRc::new(VecModel::from(vec![offer("a", true), offer("b", false)])));
    let removed = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&removed);
    settings.on_uninstall_plugin(move |name| seen.borrow_mut().push(name.to_string()));
    let buttons = ElementHandle::find_by_accessible_label(&window, "Uninstall");
    for one in buttons.filter(|one| one.accessible_enabled() == Some(true)) {
        one.invoke_accessible_default_action();
    }
    assert_eq!(*removed.borrow(), ["a"]);
}

#[test]
fn a_market_opens_from_its_row() {
    let window = window();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("market".into());
    let market = MarketRow { name: "some-market".into(), url: "u".into(), gone: false };
    settings.set_markets(ModelRc::new(VecModel::from(vec![market])));
    let opened = Rc::new(RefCell::new(String::new()));
    let seen = Rc::clone(&opened);
    settings.on_open_market(move |name| *seen.borrow_mut() = name.to_string());
    let updated = Rc::new(RefCell::new(String::new()));
    let asked = Rc::clone(&updated);
    settings.on_update_market(move |name| *asked.borrow_mut() = name.to_string());
    for button in ElementHandle::find_by_accessible_label(&window, "Update") {
        button.invoke_accessible_default_action();
    }
    assert_eq!((updated.borrow().as_str(), opened.borrow().as_str()), ("some-market", ""));
    for row in ElementHandle::find_by_accessible_label(&window, "some-market") {
        row.invoke_accessible_default_action();
    }
    assert_eq!(*opened.borrow(), "some-market");
}

#[test]
fn the_list_can_be_updated_even_when_everything_is_installed() {
    let window = window();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_official("ours".into());
    let updated = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&updated);
    settings.on_update_market(move |name| seen.borrow_mut().push(name.to_string()));
    for (section, expected) in [("core", 1), ("highlight", 1), ("theme", 1), ("hosting", 0), ("market", 0)] {
        settings.set_section(section.into());
        updated.borrow_mut().clear();
        for button in ElementHandle::find_by_element_type_name(&window, "IconButton")
            .filter(|one| one.accessible_label().is_some_and(|text| text == "Update list"))
        {
            button.invoke_accessible_default_action();
        }
        assert_eq!(*updated.borrow(), vec!["ours"; expected], "{section}");
    }
}

#[test]
fn a_moved_marketplace_asks_for_its_new_location() {
    let window = window();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("theme".into());
    settings.set_official("ours".into());
    let found = |kind: &str, label: &str| {
        let all = ElementHandle::find_by_element_type_name(&window, kind);
        all.filter(|one| one.accessible_label().is_some_and(|text| text == label)).collect::<Vec<_>>()
    };
    let buttons = |label: &str| found("ActionButton", label);
    // 還在原位時不多一個輸入框
    assert_eq!(buttons("Change location").len(), 0);
    settings.set_official_gone(true);
    let update = found("IconButton", "Update list");
    assert_eq!(update.iter().map(ElementHandle::accessible_enabled).collect::<Vec<_>>(), [Some(false)]);
    let empty = buttons("Change location");
    assert_eq!(empty.iter().map(ElementHandle::accessible_enabled).collect::<Vec<_>>(), [Some(false)]);
    // 打開的市集隨時可以改
    settings.set_section("market".into());
    settings.set_market("other".into());
    assert_eq!(buttons("Change location").len(), 1);
}

#[test]
fn a_removed_builtin_is_installed_back_without_the_market() {
    let window = window();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("hosting".into());
    settings.set_market_busy(true);
    let offer = OfferRow { spec: "GitLab".into(), name: "gitlab".into(), builtin: true, ..OfferRow::default() };
    settings.set_offers(ModelRc::new(VecModel::from(vec![offer])));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&asked);
    settings.on_set_plugin_enabled(move |id, on| seen.borrow_mut().push((id.to_string(), on)));
    for button in ElementHandle::find_by_element_type_name(&window, "ActionButton")
        .filter(|one| one.accessible_label().is_some_and(|text| text == "Install"))
    {
        button.invoke_accessible_default_action();
    }
    assert_eq!(*asked.borrow(), [("gitlab".to_owned(), true)]);
}

#[test]
fn the_plugin_button_lights_up_on_every_page_under_plugins() {
    let window = window();
    window.set_page(1);
    let lit = |name: &str| {
        let buttons = ElementHandle::find_by_accessible_label(&window, name);
        buttons
            .filter(|one| one.type_name().is_some_and(|kind| kind == "ActionButton" || kind == "IconButton"))
            .any(|one| one.accessible_checked() == Some(true))
    };
    for group in GROUPS {
        let own = [(group.id, group.title)];
        for (id, _) in if group.pages.is_empty() { &own } else { group.pages } {
            window.global::<Settings<'_>>().set_section((*id).into());
            let under = group.id == PLUGIN_GROUP;
            let keys = *id == SHORTCUTS;
            let expected = (under, keys, !under && !keys);
            assert_eq!((lit("Extensions"), lit("Shortcuts"), lit("Settings")), expected, "{id}");
        }
    }
}

/// 選 App 的列按鈕最多：視窗窄的時候縮的是說明，按鈕不能跑出卡片，也不能擠到字被截掉
#[test]
fn the_buttons_of_a_setting_stay_inside_the_card() {
    let window = window();
    window.window().set_size(LogicalSize::new(1280.0, 780.0));
    window.set_page(1);
    window.global::<Inspector<'_>>().set_right_width(420.0);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("open".into());
    settings.set_parts(ModelRc::new(VecModel::from(parts())));
    for (folder, reset, last) in [("", false, "default"), ("/f", false, "Inherit again")] {
        let help = "Opens plain text files when no app is set for the extension; follows the system default when empty";
        let row = SettingRow {
            label: "Plain text files".into(),
            help: help.into(),
            kind: 3,
            section: "open".into(),
            part: "open".into(),
            reset,
            ..SettingRow::default()
        };
        settings.set_folder(folder.into());
        settings.set_rows(ModelRc::new(VecModel::from(vec![row])));
        let card = ElementHandle::find_by_element_type_name(&window, "SettingCard").next().unwrap();
        let edge = card.absolute_position().x + card.size().width;
        let view = ElementHandle::find_by_element_type_name(&window, "ScrollView").last().unwrap();
        assert!(edge <= view.absolute_position().x + view.size().width, "{last}: the card is wider than the page");
        for label in ["Choose…", last] {
            let button = ElementHandle::find_by_accessible_label(&window, label).next().unwrap();
            let text = button.query_descendants().match_inherits("Text").find_first().unwrap();
            let (end, spare) =
                (button.absolute_position().x + button.size().width, button.size().width - text.size().width);
            assert!(end <= edge && spare >= 28.0, "{label}: ends at {end}/{edge}, {spare} around its text");
        }
    }
}

/// 打字時游標留在搜尋框；結果在最窄的側欄也放得下、點得到；清掉字就回到分頁清單
#[test]
fn searching_lists_results_in_place_of_the_pages() {
    let window = window();
    window.set_page(1);
    window.global::<Inspector<'_>>().set_right_width(304.0);
    let settings = window.global::<Settings<'_>>();
    let page = PageRow { id: "run".into(), title: "Background runs".into(), ..PageRow::default() };
    settings.set_pages(ModelRc::new(VecModel::from(vec![page])));
    let weak = window.as_weak();
    settings.on_look(move || {
        let shown = weak.unwrap();
        let state = shown.global::<Settings<'_>>();
        let hit = HitRow {
            key: "claude.on_limit".into(),
            title: "A name that is a good deal longer than the sidebar is wide at its narrowest".into(),
            place: "Agent › Background runs".into(),
            ..HitRow::default()
        };
        let count = if state.get_query() == "none" { 0 } else { 2 };
        state.set_hits(ModelRc::new(VecModel::from(vec![hit; count])));
    });
    let opened = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&opened);
    settings.on_open_hit(move |hit| seen.borrow_mut().push(hit.key.to_string()));
    let nav = ElementHandle::find_by_element_type_name(&window, "SettingsNav").next().unwrap();
    let lines = |kind: &str| nav.query_descendants().match_type_name(kind).find_all();
    let field = lines("TextField").pop().unwrap();
    assert!(lines("HitLine").is_empty());
    field.set_accessible_value("quota");
    let hits = lines("HitLine");
    assert_eq!((hits.len(), settings.get_query().as_str()), (2, "quota"));
    assert!(ElementHandle::find_by_accessible_label(&window, "Background runs").next().is_none());
    let edge = nav.absolute_position().x + nav.size().width;
    let below = field.absolute_position().y + field.size().height;
    for hit in &hits {
        assert!(hit.absolute_position().y >= below, "a result is under the search box");
        assert!(hit.absolute_position().x + hit.size().width <= edge && hit.size().height >= HIT);
        hit.invoke_accessible_default_action();
    }
    assert_eq!(*opened.borrow(), ["claude.on_limit", "claude.on_limit"]);
    field.set_accessible_value("none");
    assert_eq!((lines("HitLine").len(), lines("Caption").len()), (0, 1), "says that nothing was found");
    ElementHandle::find_by_accessible_label(&window, "Clear search").next().unwrap().invoke_accessible_default_action();
    assert_eq!(settings.get_query(), "");
    assert!(ElementHandle::find_by_accessible_label(&window, "Background runs").next().is_some());
}

#[test]
fn a_found_setting_is_scrolled_into_view() {
    let window = window();
    window.window().set_size(LogicalSize::new(1280.0, 500.0));
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("run".into());
    settings.set_parts(ModelRc::new(VecModel::from(parts())));
    let row = |index: usize| SettingRow {
        key: format!("key{index}").into(),
        text: format!("value {index}").into(),
        section: "run".into(),
        part: "model".into(),
        ..SettingRow::default()
    };
    settings.set_rows(ModelRc::new(VecModel::from((0..20).map(row).collect::<Vec<_>>())));
    let page = ElementHandle::find_by_element_type_name(&window, "SettingsPage").next().unwrap();
    let view = page.query_descendants().match_type_name("ScrollView").find_first().unwrap();
    // 捲到看不見的列找不到；用欄位的內容認是哪一列
    let inside = |index: usize| {
        let wanted = format!("value {index}");
        page.query_descendants().match_type_name("TextField").find_all().iter().any(|field| {
            let top = field.absolute_position().y - view.absolute_position().y;
            let whole = top >= 0.0 && top + field.size().height <= view.size().height;
            whole && field.accessible_value().is_some_and(|text| text == wanted.as_str())
        })
    };
    assert!(inside(0) && !inside(15));
    for (request, index) in [(1, 15), (2, 0), (3, 19), (4, 19)] {
        settings.set_found(format!("key{index}").into());
        settings.set_found_request(request);
        for _ in 0..3 {
            mock_elapsed_time(Duration::from_millis(50));
        }
        assert!(inside(index), "{index}");
    }
    // 從別的分頁跳過來：頁面先回到最上面、列重新建立，再捲到那一列
    settings.set_section("commit".into());
    mock_elapsed_time(Duration::from_millis(50));
    assert!(!inside(0));
    settings.set_section("run".into());
    settings.set_parts(ModelRc::new(VecModel::from(parts())));
    settings.set_found("key17".into());
    settings.set_found_request(5);
    for _ in 0..3 {
        mock_elapsed_time(Duration::from_millis(50));
    }
    assert!(inside(17) && !inside(0));
}

/// 預設的主題不能解除安裝、使用中的按鈕字不同：色塊與按鈕仍要跟別列對齊
#[test]
fn every_theme_row_lines_up() {
    let window = window();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("theme".into());
    let colors = || ModelRc::new(VecModel::from(vec![Color::default(); 5]));
    let row =
        |removable, current| ThemeRow { removable, current, dark: colors(), light: colors(), ..ThemeRow::default() };
    settings.set_themes(ModelRc::new(VecModel::from(vec![row(false, false), row(true, true), row(true, false)])));
    let section = ElementHandle::find_by_element_type_name(&window, "ThemesSection").next().unwrap();
    let columns = |kind: &str, labels: &[&str]| -> Vec<(f32, f32)> {
        let found = section.query_descendants().match_type_name(kind).find_all();
        let shown = found.iter().filter(|one| {
            one.size().height > 0.0
                && (labels.is_empty() || one.accessible_label().is_some_and(|text| labels.contains(&text.as_str())))
        });
        shown.map(|one| (one.absolute_position().x, one.size().width)).collect()
    };
    let swatches = columns("Swatches", &[]);
    assert_eq!(swatches.len(), 6);
    for pair in swatches.chunks(2) {
        assert_eq!(Some(pair), swatches.chunks(2).next());
    }
    for (labels, count) in [(&["Uninstall"][..], 2), (&["Apply", "In use"][..], 3)] {
        let found = columns("ActionButton", labels);
        assert_eq!(found.len(), count, "{labels:?}");
        assert!(found.iter().all(|one| Some(one) == found.first()), "{labels:?}: {found:?}");
    }
}

/// 沒有儲存鈕：離開欄位或按 Enter 就存，打字途中不存；存檔重填這幾列時，剛點進去的欄位不能失去焦點
#[test]
fn a_field_is_saved_when_it_is_left() {
    let window = window();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("run".into());
    settings.set_parts(ModelRc::new(VecModel::from(parts())));
    let row = |key: &str| SettingRow { key: key.into(), part: "model".into(), ..SettingRow::default() };
    settings.set_rows(ModelRc::new(VecModel::from(vec![row("a"), row("b")])));
    let saved = Rc::new(RefCell::new(Vec::new()));
    let (seen, weak) = (Rc::clone(&saved), window.as_weak());
    settings.on_save(move || {
        let rows = weak.unwrap().global::<Settings<'_>>().get_rows();
        seen.borrow_mut().push(rows.iter().map(|one| one.text.to_string()).collect::<Vec<_>>());
        // 跟真的一樣：存好後整份重填
        for index in 0..rows.row_count() {
            let filled = SettingRow { is_default: true, ..rows.row_data(index).unwrap() };
            rows.set_row_data(index, filled);
        }
    });
    let page = ElementHandle::find_by_element_type_name(&window, "SettingsPage").next().unwrap();
    let press = |key: SharedString| window.window().dispatch_event(WindowEvent::KeyPressed { text: key });
    let enter = |index: usize| {
        let field = page.query_descendants().match_type_name("TextField").find_all().into_iter().nth(index).unwrap();
        let (corner, size) = (field.absolute_position(), field.size());
        let position = LogicalPosition::new(corner.x + size.width / 2.0, corner.y + size.height / 2.0);
        let left = PointerEventButton::Left;
        window.window().dispatch_event(WindowEvent::PointerPressed { position, button: left });
        window.window().dispatch_event(WindowEvent::PointerReleased { position, button: left });
        mock_elapsed_time(Duration::from_millis(20));
    };
    enter(0);
    press("x".into());
    press("y".into());
    assert!(saved.borrow().is_empty(), "nothing is saved while typing");
    enter(1);
    assert_eq!(*saved.borrow(), [["xy", ""]]);
    press("z".into());
    press(Key::Return.into());
    assert_eq!(saved.borrow().last().unwrap(), &["xy", "z"]);
    let buttons = ElementHandle::find_by_accessible_label(&window, "Save").count();
    assert_eq!(buttons, 0);
}

/// 左下角三顆按鈕：放不下時只留圖示，不能跑出側欄，也不能把字截短
#[test]
fn the_buttons_under_the_sidebar_fit_at_every_width() {
    let window = window();
    // 設得寬、視窗卻窄的時候，側欄會被壓到比設定的小
    for (across, width, named) in [(1400.0, 200.0, 1), (1400.0, 520.0, 3), (960.0, 320.0, 1)] {
        window.window().set_size(LogicalSize::new(across, 800.0));
        window.global::<Inspector<'_>>().set_left_width(width);
        let bar = ElementHandle::find_by_element_type_name(&window, "Sidebar").next().unwrap();
        let edge = bar.absolute_position().x + bar.size().width;
        let shown = |kind: &str| {
            let found = bar.query_descendants().match_type_name(kind).find_all().into_iter();
            found
                .filter(|one| {
                    one.accessible_label()
                        .is_some_and(|label| ["Settings", "Extensions", "Shortcuts"].contains(&label.as_str()))
                })
                .collect::<Vec<_>>()
        };
        let (buttons, icons) = (shown("ActionButton"), shown("IconButton"));
        assert_eq!((buttons.len(), icons.len()), (named, 3 - named), "{width}");
        for one in buttons.iter().chain(&icons) {
            let end = one.absolute_position().x + one.size().width;
            assert!(end <= edge && one.size().width >= HIT, "{:?} ends at {end}/{edge}", one.accessible_label());
        }
    }
}

#[test]
fn the_remove_button_is_not_squeezed_by_the_note_beside_it() {
    let window = window();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("core".into());
    settings.set_plugin(PluginRow { id: "a".into(), removable: true, enabled: true, ..PluginRow::default() });
    let width = |across: f32| {
        window.window().set_size(LogicalSize::new(across, 800.0));
        mock_elapsed_time(Duration::from_millis(50));
        ElementHandle::find_by_accessible_label(&window, "Remove").next().map(|one| one.size().width)
    };
    assert!(width(4000.0).is_some_and(|roomy| roomy > HIT));
    assert_eq!(width(1100.0), width(4000.0));
}
