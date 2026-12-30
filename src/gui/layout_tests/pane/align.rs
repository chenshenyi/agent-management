//! 各分頁共用的排版：列尾與上面那一行的按鈕同一條線、區塊標題只有一行、沒有東西時先說明再給按鈕。

use am_plugin::{Action, Response, TabRow};
use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle as _;
use slint::platform::update_timers_and_animations;

use crate::gui::addons::rows;
use crate::gui::layout_tests::window;
use crate::gui::ui::{AppWindow, Inspector};

fn pane(width: f32) -> AppWindow {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(width);
    inspector.set_root("/".into());
    inspector.set_external_tab("quick".into());
    window
}

fn show(window: &AppWindow, mut response: Response) {
    rows::fill(&window.global::<Inspector<'_>>(), &mut response);
    update_timers_and_animations();
}

fn found(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label).next().unwrap_or_else(|| panic!("no {label}"))
}

fn middle(element: &ElementHandle) -> (f32, f32) {
    let (at, size) = (element.absolute_position(), element.size());
    (at.x + size.width / 2.0, at.y + size.height / 2.0)
}

#[test]
fn a_row_shows_one_button_and_its_menu_in_line_with_the_header() {
    let window = pane(304.0);
    let row = TabRow {
        id: "a".to_owned(),
        text: "Nightly".to_owned(),
        buttons: vec![Action::new("run", "Run").icon("play"), Action::new("", "").icon("more")],
        menu: vec![Action::new("copy", "Copy to…")],
        ..TabRow::default()
    };
    let corner = vec![Action::new("new", "New quick command").icon("plus")];
    show(&window, Response { rows: vec![row], lines: vec!["Commands".to_owned()], corner, ..Response::default() });
    let (more, plus) = (found(&window, "More for Nightly"), found(&window, "New quick command"));
    assert!((middle(&more).0 - middle(&plus).0).abs() < 0.5, "{:?} {:?}", middle(&more), middle(&plus));
    assert!(ElementHandle::find_by_accessible_label(&window, "Copy to…").next().is_none());
    more.invoke_accessible_default_action();
    update_timers_and_animations();
    assert!(ElementHandle::find_by_accessible_label(&window, "Copy to…").next().is_some());
}

#[test]
fn a_section_title_stays_on_one_line_in_the_narrowest_pane() {
    let window = pane(304.0);
    let plain = TabRow { id: "plain".to_owned(), text: "Plain".to_owned(), ..TabRow::default() };
    let title = TabRow {
        id: "title".to_owned(),
        text: "Compared with a-branch-with-a-very-long-name (12 files)".to_owned(),
        detail: "Merging would conflict in 2 files".to_owned(),
        expanded: Some(true),
        strong: true,
        buttons: vec![Action::new("all", "View all changes").icon("eye")],
        ..TabRow::default()
    };
    show(&window, Response { rows: vec![plain.clone(), title.clone()], ..Response::default() });
    assert_eq!(
        found(&window, &title.text).size().height.to_bits(),
        found(&window, &plain.text).size().height.to_bits()
    );
}

#[test]
fn an_empty_pane_says_why_first_and_offers_the_next_step_under_it() {
    let window = pane(420.0);
    let footer = vec![Action::new("new", "New one")];
    show(&window, Response { lines: vec!["Nothing yet.".to_owned()], footer, ..Response::default() });
    let pane = ElementHandle::find_by_element_type_name(&window, "ExternalPane").next().unwrap();
    let button = found(&window, "New one");
    assert!((button.absolute_position().x - pane.absolute_position().x).abs() < 1.0);
    assert!(button.absolute_position().y >= pane.absolute_position().y + 24.0);
}

#[test]
fn the_menu_of_a_filtered_list_takes_no_line_of_its_own() {
    let window = pane(304.0);
    let chip = |id: &str, group: &str| Action { section: group.to_owned(), ..Action::new(id, id) };
    let filters = vec![chip("Pending", "state"), chip("GitHub", "service")];
    let row = TabRow { id: "a".to_owned(), text: "First".to_owned(), ..TabRow::default() };
    let more = vec![Action::new("clear", "Clear handled")];
    show(&window, Response { rows: vec![row], filters, more, ..Response::default() });
    let (menu, first, second) = (found(&window, "More"), found(&window, "Pending"), found(&window, "GitHub"));
    assert!((middle(&menu).1 - middle(&first).1).abs() < 0.5, "{:?} {:?}", middle(&menu), middle(&first));
    let gap = found(&window, "First").absolute_position().y - (second.absolute_position().y + second.size().height);
    assert!(gap < 16.0, "{gap}");
}
