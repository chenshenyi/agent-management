//! 語言掃描的結果頁。

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, LogicalSize, ModelRc, VecModel};

use super::window;
use crate::gui::ui::{AppWindow, Scan, ScanFile, ScanRow, Settings};

fn page() -> AppWindow {
    let window = window();
    window.window().set_size(LogicalSize::new(1280.0, 1600.0));
    window.set_page(1);
    window.global::<Settings<'_>>().set_section("highlight".into());
    let rows = |names: &[&str]| {
        let row = |name: &&str| ScanRow {
            name: (*name).into(),
            title: (*name).into(),
            detail: ".x (3)".into(),
            picked: true,
        };
        ModelRc::new(VecModel::from(names.iter().map(row).collect::<Vec<_>>()))
    };
    let scan = window.global::<Scan<'_>>();
    scan.set_missing(rows(&["new"]));
    scan.set_missing_picked(1);
    scan.set_unsupported(rows(&["unknown"]));
    scan.set_unused(rows(&["old", "older"]));
    scan.set_unused_picked(2);
    window
}

fn buttons(window: &AppWindow, label: &str) -> Vec<ElementHandle> {
    let all = ElementHandle::find_by_element_type_name(window, "ActionButton");
    all.filter(|one| one.accessible_label().is_some_and(|text| text == label)).collect()
}

#[test]
fn the_scan_opens_its_own_page_and_goes_back() {
    let window = page();
    assert_eq!((buttons(&window, "Scan files").len(), buttons(&window, "Scan again").len()), (1, 0));
    window.global::<Scan<'_>>().set_open(true);
    assert_eq!((buttons(&window, "Scan files").len(), buttons(&window, "Scan again").len()), (0, 1));
    for back in buttons(&window, "‹ All extensions") {
        back.invoke_accessible_default_action();
    }
    assert_eq!(buttons(&window, "Scan files").len(), 1);
}

#[test]
fn ticks_and_buttons_belong_to_their_own_section() {
    let window = page();
    let scan = window.global::<Scan<'_>>();
    scan.set_open(true);
    let done = Rc::new(RefCell::new(Vec::new()));
    let (picks, installs, uninstalls) = (Rc::clone(&done), Rc::clone(&done), Rc::clone(&done));
    scan.on_pick(move |missing, name, on| picks.borrow_mut().push(format!("{missing} {name} {on}")));
    scan.on_install(move || installs.borrow_mut().push("install".to_owned()));
    scan.on_uninstall(move || uninstalls.borrow_mut().push("uninstall".to_owned()));
    for label in ["Select new", "Select older"] {
        for one in ElementHandle::find_by_accessible_label(&window, label) {
            one.invoke_accessible_default_action();
        }
    }
    for label in ["Install selected", "Uninstall selected"] {
        for one in buttons(&window, label) {
            one.invoke_accessible_default_action();
        }
    }
    assert_eq!(*done.borrow(), ["true new false", "false older false", "install", "uninstall"]);
    // 一個都沒勾就不能按
    scan.set_unused_picked(0);
    assert!(buttons(&window, "Uninstall selected").iter().all(|one| one.accessible_enabled() == Some(false)));
}

#[test]
fn a_row_lists_where_its_files_are() {
    let window = page();
    let scan = window.global::<Scan<'_>>();
    scan.set_open(true);
    let done = Rc::new(RefCell::new(Vec::new()));
    let (views, reveals) = (Rc::clone(&done), Rc::clone(&done));
    scan.on_view(move |name| views.borrow_mut().push(format!("view {name}")));
    scan.on_reveal(move |path| reveals.borrow_mut().push(format!("reveal {path}")));
    let press = |label: &str| {
        for one in ElementHandle::find_by_accessible_label(&window, label) {
            one.invoke_accessible_default_action();
        }
    };
    // 沒有檔案的那一區沒有這個按鈕
    for title in ["new", "unknown", "old"] {
        press(&format!("See where the {title} files are"));
    }
    scan.set_files(ModelRc::new(VecModel::from(vec![ScanFile { path: "/home/a.x".into(), shown: "~/a.x".into() }])));
    press("Show ~/a.x in Finder");
    scan.set_viewed("unknown".into());
    press("Show ~/a.x in Finder");
    press("Hide where the unknown files are");
    assert_eq!(*done.borrow(), ["view new", "view unknown", "reveal /home/a.x", "view unknown"]);
}
