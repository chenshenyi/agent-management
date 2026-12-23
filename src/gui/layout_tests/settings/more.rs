//! 收進「⋯」與「進階」的東西還是按得到。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle, mock_elapsed_time};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle as _, LogicalPosition, ModelRc, VecModel};

use crate::gui::layout_tests::window;
use crate::gui::settings::folder::parts;
use crate::gui::ui::{
    AppWindow, ClaudeCode, ClaudeItem, MarketRow, MenuChoice, OfferRow, PluginRow, SettingRow, Settings, ThemeRow,
};

/// 按鈕與它裡面的字都叫這個名稱，只算按鈕
fn labelled(window: &AppWindow, label: &str) -> Vec<ElementHandle> {
    let found = ElementHandle::find_by_accessible_label(window, label);
    found.filter(|one| one.accessible_role() != Some(AccessibleRole::Text)).collect()
}

/// 打開「⋯」，按裡面的一項
fn choose(window: &AppWindow, more: &str, item: &str) {
    let [button] = labelled(window, more).try_into().unwrap_or_else(|found: Vec<_>| panic!("{more}: {}", found.len()));
    // 選單裡的座標從選單的左上角算，也就是按鈕的左下角
    let origin = (button.absolute_position().x, button.absolute_position().y + button.size().height);
    button.invoke_accessible_default_action();
    mock_elapsed_time(Duration::from_millis(50));
    // 選單項目只有字，沒有自己的角色
    let texts = ElementHandle::find_by_accessible_label(window, item)
        .filter(|one| one.accessible_role() == Some(AccessibleRole::Text));
    let [choice] =
        texts.collect::<Vec<_>>().try_into().unwrap_or_else(|found: Vec<_>| panic!("{item}: {}", found.len()));
    let (corner, size) = (choice.absolute_position(), choice.size());
    let position =
        LogicalPosition::new(origin.0 + corner.x + size.width / 2.0, origin.1 + corner.y + size.height / 2.0);
    let left = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button: left },
        WindowEvent::PointerReleased { position, button: left },
    ] {
        window.window().dispatch_event(event);
    }
    mock_elapsed_time(Duration::from_millis(50));
}

fn record(seen: &Rc<RefCell<Vec<String>>>, what: &'static str) -> impl Fn(slint::SharedString) + 'static {
    let seen = Rc::clone(seen);
    move |name| seen.borrow_mut().push(format!("{what} {name}"))
}

#[test]
fn what_moved_into_the_menus_still_works() {
    let window = window();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    let seen = Rc::new(RefCell::new(Vec::new()));
    settings.on_uninstall_plugin(record(&seen, "uninstall"));
    settings.on_install_plugin(record(&seen, "install"));
    settings.on_remove_market(record(&seen, "remove"));
    settings.on_update_market(record(&seen, "update"));
    settings.on_open_market(record(&seen, "open"));

    settings.set_section("highlight".into());
    let offer = |name: &str, installed| OfferRow {
        name: name.into(),
        spec: format!("{name}@m").into(),
        installed,
        ..OfferRow::default()
    };
    settings.set_offers(ModelRc::new(VecModel::from(vec![offer("a", true), offer("b", false)])));
    assert!(labelled(&window, "More for b").is_empty(), "only an installed one can be uninstalled");
    choose(&window, "More for a", "Uninstall");
    choose(&window, "More for a", "Reinstall");

    settings.set_section("theme".into());
    let theme = ThemeRow { id: "nord".into(), title: "Nord".into(), removable: true, ..ThemeRow::default() };
    settings.set_themes(ModelRc::new(VecModel::from(vec![theme])));
    choose(&window, "More for Nord", "Uninstall");

    settings.set_section("market".into());
    let market = MarketRow { name: "shop".into(), url: "u".into(), gone: false };
    settings.set_markets(ModelRc::new(VecModel::from(vec![market])));
    for row in labelled(&window, "shop") {
        row.invoke_accessible_default_action();
    }
    settings.set_market("shop".into());
    for button in labelled(&window, "Update") {
        button.invoke_accessible_default_action();
    }
    assert!(labelled(&window, "Change location").is_empty());
    choose(&window, "More", "Change location");
    assert_eq!(labelled(&window, "Change location").len(), 1, "asks where it went");
    choose(&window, "More", "Remove marketplace");
    assert_eq!(
        *seen.borrow(),
        ["uninstall a", "install a@m", "uninstall nord", "open shop", "update shop", "remove shop"]
    );
}

#[test]
fn a_claude_code_row_shows_one_button_and_keeps_the_rest_in_its_menu() {
    let window = window();
    window.set_page(1);
    window.global::<Settings<'_>>().set_section("claude-plugins".into());
    let page = window.global::<ClaudeCode<'_>>();
    let choice = |id: &str| MenuChoice { id: id.into(), title: id.into() };
    let more = ModelRc::new(VecModel::from(vec![choice("renew"), choice("drop")]));
    let item = ClaudeItem { id: "x@y".into(), title: "x".into(), more, ..ClaudeItem::default() };
    page.set_items(ModelRc::new(VecModel::from(vec![item])));
    let pressed = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&pressed);
    page.on_press(move |id, on| seen.borrow_mut().push((id.to_string(), on.to_string())));
    choose(&window, "More for x", "drop");
    assert_eq!(*pressed.borrow(), [("drop".to_owned(), "x@y".to_owned())]);
}

#[test]
fn the_batch_buttons_appear_without_moving_the_list() {
    let window = window();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("core".into());
    let row = PluginRow { id: "a".into(), title: "a".into(), removable: true, ..PluginRow::default() };
    settings.set_plugins(ModelRc::new(VecModel::from(vec![row])));
    let top = || labelled(&window, "Select a").first().unwrap().absolute_position().y;
    let before = top();
    assert!(labelled(&window, "Remove").is_empty() && labelled(&window, "Enable").is_empty());
    settings.set_picked_count(1);
    assert_eq!((labelled(&window, "Remove").len(), labelled(&window, "Enable").len()), (1, 1));
    assert_eq!(top().to_bits(), before.to_bits());
}

#[test]
fn the_advanced_part_is_folded_until_asked_for() {
    let window = window();
    window.set_page(1);
    let settings = window.global::<Settings<'_>>();
    settings.set_section("run".into());
    settings.set_parts(ModelRc::new(VecModel::from(parts())));
    let row = |part: &str| SettingRow { key: part.into(), part: part.into(), ..SettingRow::default() };
    settings.set_rows(ModelRc::new(VecModel::from(vec![row("model"), row("advanced")])));
    let fields = || {
        let page = ElementHandle::find_by_element_type_name(&window, "SettingsPage").next().unwrap();
        page.query_descendants().match_type_name("SettingLine").find_all().len()
    };
    assert_eq!(fields(), 1);
    for title in labelled(&window, "Advanced") {
        title.invoke_accessible_default_action();
    }
    assert!(settings.get_advanced());
    assert_eq!(fields(), 2);
}
