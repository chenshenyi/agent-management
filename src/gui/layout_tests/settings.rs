//! 設定頁與它的入口。

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::window;
use crate::gui::ui::{MarketRow, OfferRow, PluginRow, Settings};
use crate::model::settings::{GROUPS, PLUGIN_GROUP};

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
    let boxes: Vec<_> = ElementHandle::find_by_accessible_label(&window, "選取 a").collect();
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
    let buttons = ElementHandle::find_by_accessible_label(&window, "解除安裝");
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
    let market = MarketRow { name: "some-market".into(), url: "u".into() };
    settings.set_markets(ModelRc::new(VecModel::from(vec![market])));
    let opened = Rc::new(RefCell::new(String::new()));
    let seen = Rc::clone(&opened);
    settings.on_open_market(move |name| *seen.borrow_mut() = name.to_string());
    let updated = Rc::new(RefCell::new(String::new()));
    let asked = Rc::clone(&updated);
    settings.on_update_market(move |name| *asked.borrow_mut() = name.to_string());
    for button in ElementHandle::find_by_accessible_label(&window, "更新") {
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
        for button in ElementHandle::find_by_element_type_name(&window, "ActionButton")
            .filter(|one| one.accessible_label().is_some_and(|text| text == "更新清單"))
        {
            button.invoke_accessible_default_action();
        }
        assert_eq!(*updated.borrow(), vec!["ours"; expected], "{section}");
    }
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
        .filter(|one| one.accessible_label().is_some_and(|text| text == "安裝"))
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
            .filter(|one| one.type_name().is_some_and(|kind| kind == "ActionButton"))
            .any(|one| one.accessible_checked() == Some(true))
    };
    for group in GROUPS {
        let own = [(group.id, group.title)];
        for (id, _) in if group.pages.is_empty() { &own } else { group.pages } {
            window.global::<Settings<'_>>().set_section((*id).into());
            let under = group.id == PLUGIN_GROUP;
            assert_eq!((lit("Plugin"), lit("設定")), (under, !under), "{id}");
        }
    }
}
