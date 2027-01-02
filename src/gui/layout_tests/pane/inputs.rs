//! 各種欄位的輸入方式：加減、從清單挑、日期與清除；最窄的側欄也放得下。

use std::cell::RefCell;
use std::rc::Rc;

use am_plugin::{Choice, Field, Kind};
use slint::platform::{Key, WindowEvent, update_timers_and_animations};
use slint::{ComponentHandle as _, SharedString};

use super::fields;
use crate::gui::layout_tests::find::{center, click, labelled, named, press};
use crate::gui::layout_tests::window;
use crate::gui::ui::{AppWindow, Inspector};

type Sent = Rc<RefCell<Vec<String>>>;

/// 一格放進最窄的側欄，記下送出了什麼
fn pane(field: Field) -> (AppWindow, Sent) {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(304.0);
    inspector.set_root("/".into());
    inspector.set_external_tab("heavy".into());
    fields(&window, vec![field], Vec::new(), true);
    let sent = Sent::default();
    let record = Rc::clone(&sent);
    inspector.on_external_field(move |_, id, text, done| record.borrow_mut().push(format!("{id}={text} {done}")));
    (window, sent)
}

fn key(window: &AppWindow, key: impl Into<SharedString>) {
    window.window().dispatch_event(WindowEvent::KeyPressed { text: key.into() });
}

fn options() -> Vec<Choice> {
    ["bug", "help", "ui"].map(Choice::named).to_vec()
}

#[test]
fn a_number_is_stepped_inside_its_range_without_a_text_box() {
    let field = Field { min: Some(1), max: Some(3), ..Field::named(Kind::Number, "count", "How many", "2") };
    let (window, sent) = pane(field);
    assert!(named(&window, "TextField", "How many").is_empty());
    for button in ["One more", "One more", "One fewer"] {
        press(&window, button);
        update_timers_and_animations();
    }
    assert_eq!(*sent.borrow(), ["count=3 false", "count=2 false"], "到頂就不再加");
}

#[test]
fn one_is_chosen_from_a_list() {
    let (window, sent) = pane(Field::named(Kind::Choice, "one", "Milestone", "bug").options(options()));
    let open = || click(&window, center(&named(&window, "Picker", "Milestone").remove(0)));
    open();
    press(&window, "ui");
    assert!(labelled(&window, "help").is_empty(), "挑好就關掉");
    assert_eq!(*sent.borrow(), ["one=ui false"]);
}

#[test]
fn several_are_ticked_without_closing_the_list() {
    let (window, sent) = pane(Field::named(Kind::Choices, "some", "Labels", "bug").options(options()));
    click(&window, center(&named(&window, "Picker", "Labels").remove(0)));
    press(&window, "ui");
    press(&window, "bug");
    assert_eq!(*sent.borrow(), ["some=bug,ui false", "some=ui false"], "好幾個的挑了還開著");
}

#[test]
fn a_list_that_is_not_known_yet_is_typed() {
    let (window, _) = pane(Field::named(Kind::Choices, "some", "Labels", "bug"));
    assert_eq!(named(&window, "TextField", "Labels").remove(0).accessible_value().unwrap(), "bug");
}

#[test]
fn a_date_is_typed_or_chosen_from_the_month() {
    let (window, sent) = pane(Field::named(Kind::Date, "due", "Due date", "2027-01-20").optional());
    press(&window, "Choose a date");
    press(&window, "Next month");
    press(&window, "2027-02-03");
    assert_eq!(*sent.borrow(), ["due=2027-02-03 false"]);
    let typed = || named(&window, "TextField", "Due date").remove(0).accessible_value().unwrap();
    assert_eq!(typed(), "2027-02-03");
    // 鍵盤：往下一週、往右一天
    press(&window, "Choose a date");
    key(&window, Key::DownArrow);
    key(&window, Key::RightArrow);
    key(&window, Key::Return);
    assert_eq!(typed(), "2027-02-11");
    press(&window, "Choose a date");
    press(&window, "No date");
    assert_eq!((typed().as_str(), sent.borrow().last().unwrap().as_str()), ("", "due= false"));
}

#[test]
fn a_search_box_is_cleared_with_one_press() {
    let (window, sent) = pane(Field::search("filter", "Find", "cart"));
    press(&window, "Clear");
    assert_eq!(*sent.borrow(), ["filter= false"]);
    assert!(labelled(&window, "Clear").is_empty());
}
