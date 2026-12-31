//! 分頁的列與說明那一行：按鈕靠右對齊、放不下時換行，與佇列「一次最多幾個」的小框。

use std::cell::RefCell;
use std::rc::Rc;

use am_plugin::{Action, Field, Method, Plugin as _, Query, Response, TabRow};
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, WindowEvent, update_timers_and_animations};
use slint::{ComponentHandle as _, SharedString};

use crate::actions::Context;
use crate::gui::addons::rows;
use crate::gui::addons::tabs::heavy::Queue;
use crate::gui::layout_tests::find::{center, click, named, right_click};
use crate::gui::layout_tests::window;
use crate::gui::ui::{AppWindow, Inspector};

fn pane(width: f32) -> AppWindow {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(width);
    inspector.set_root("/".into());
    inspector.set_external_tab("heavy".into());
    window
}

fn place(window: &AppWindow, label: &str) -> (f32, f32, f32, f32) {
    let found = ElementHandle::find_by_accessible_label(window, label).next();
    let found = found.unwrap_or_else(|| panic!("no {label}"));
    let (at, size) = (found.absolute_position(), found.size());
    (at.x, at.y, size.width, size.height)
}

#[test]
fn buttons_line_up_and_every_row_is_as_high() {
    let window = pane(360.0);
    let row = |name: &str, detail: &str, buttons: &[&str]| TabRow {
        id: name.to_owned(),
        text: name.to_owned(),
        detail: detail.to_owned(),
        buttons: buttons.iter().map(|one| Action::new(*one, *one).icon("play")).collect(),
        ..TabRow::default()
    };
    let heading = TabRow { text: "Heading".to_owned(), strong: true, ..TabRow::default() };
    let rows = vec![
        row("short", "1:02", &["first"]),
        row("long", "Failed (exit code 127)", &["second"]),
        row("plain", "", &[]),
        heading,
        row("last", "", &[]),
    ];
    rows::fill(&window.global::<Inspector<'_>>(), &mut Response { rows, ..Response::default() });
    let [short, long, plain, heading_row, last] =
        ["short", "long", "plain", "Heading", "last"].map(|label| place(&window, label));
    let (first, second) = (place(&window, "first"), place(&window, "second"));
    assert!((first.0 - second.0).abs() < 0.5, "{first:?} {second:?}");
    let gaps = [long.1 - short.1, plain.1 - long.1, heading_row.1 - plain.1, last.1 - heading_row.1];
    // 標題上面多一點，其他一樣高
    assert!((gaps[0] - gaps[1]).abs() < 0.5 && (gaps[0] - gaps[3]).abs() < 0.5, "{gaps:?}");
    assert!(gaps[2] > gaps[0] + 4.0, "{gaps:?}");
}

#[test]
fn the_actions_sit_beside_the_line_they_belong_to_or_right_under_it() {
    let window = pane(360.0);
    let inspector = window.global::<Inspector<'_>>();
    let show = |line: &str| {
        let footer = vec![Action::new("pause", "Pause"), Action::new("clear", "Clear ended").disabled(true)];
        // 清單有東西時按鈕才放在說明旁邊
        let rows = vec![TabRow { text: "row".to_owned(), ..TabRow::default() }];
        rows::fill(&inspector, &mut Response { rows, lines: vec![line.to_owned()], footer, ..Response::default() });
        update_timers_and_animations();
        let whole = ElementHandle::find_by_element_type_name(&window, "ExternalPane").next().unwrap();
        let edge = whole.absolute_position().x + whole.size().width;
        (whole.absolute_position(), edge, place(&window, "Pause"), place(&window, "Clear ended"))
    };
    let (_, edge, pause, clear) = show("1 running, 2 waiting");
    assert!((clear.0 + clear.2 - (edge - 14.0)).abs() < 1.0 && pause.0 < clear.0 && (pause.1 - clear.1).abs() < 0.5);
    // 說明太長：按鈕在它下面，靠左
    let (start, _, below, _) = show(&"a very long explanation ".repeat(8));
    assert!((below.0 - start.x).abs() < 1.0 && below.1 > pause.1 + 20.0, "{below:?} {pause:?}");
}

#[test]
fn how_many_at_a_time_is_only_sent_once_it_is_typed() {
    let window = pane(304.0);
    let root = tempfile::tempdir().unwrap();
    let mut queue = Queue::new(Context::at(root.path()));
    let mut found = queue.call(Method::Tab, &Query::default()).unwrap();
    let inspector = window.global::<Inspector<'_>>();
    rows::fill(&inspector, &mut found);
    rows::fields(&inspector, found.fields.clone(), Vec::new(), true);
    let sent = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&sent);
    inspector.on_external_field(move |id, text, done| record.borrow_mut().push(format!("{id} {text} {done}")));
    let field = || named(&window, "TextField", "At most this many at a time").remove(0);
    let press = |key: SharedString| window.window().dispatch_event(WindowEvent::KeyPressed { text: key });
    click(&window, center(&field()));
    press(Key::Backspace.into());
    press(Key::Delete.into());
    for key in ["1", "2"] {
        press(key.into());
    }
    assert_eq!(*sent.borrow(), Vec::<String>::new());
    press(Key::Return.into());
    assert_eq!(*sent.borrow(), ["parallel 12 true"]);
    // 沒收下：框裡回到原本的數字
    rows::fields(&inspector, found.fields, Vec::new(), false);
    update_timers_and_animations();
    assert_eq!(field().accessible_value().unwrap(), "1");
}

#[test]
fn the_main_buttons_share_a_line_until_their_words_no_longer_fit() {
    let window = pane(304.0);
    let inspector = window.global::<Inspector<'_>>();
    let show = |names: [&str; 3]| {
        let commands = names.map(|one| Action::new(one, one)).to_vec();
        rows::fill(&inspector, &mut Response { commands, ..Response::default() });
        names.map(|one| place(&window, one))
    };
    let [first, second, third] = show(["One", "Two", "Three"]);
    assert!((first.1 - third.1).abs() < 0.5 && first.0 < second.0 && second.0 < third.0, "{first:?} {third:?}");

    let [top, middle, bottom] = show(["Send only the comments", "Approve the request", "Ask for some changes"]);
    assert!(top.1 + top.3 <= middle.1 && middle.1 + middle.3 <= bottom.1, "{top:?} {middle:?} {bottom:?}");
    assert!((top.2 - bottom.2).abs() < 0.5 && top.2 > 250.0, "{top:?} {bottom:?}");
}

/// 卡片：`pick` 的整張按得下去，沒有的按了沒事
#[test]
fn a_card_is_clicked_only_when_it_says_so() {
    let window = pane(360.0);
    let inspector = window.global::<Inspector<'_>>();
    let card = |name: &str, pick: bool| TabRow {
        id: name.to_owned(),
        text: name.to_owned(),
        meta: "bug".to_owned(),
        card: true,
        pick,
        ..TabRow::default()
    };
    let rows = vec![card("issue", true), card("plain", false)];
    rows::fill(&inspector, &mut Response { rows, ..Response::default() });
    let picked = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&picked);
    inspector.on_external_pick(move |id| record.borrow_mut().push(id.to_string()));
    for name in ["plain", "issue"] {
        click(&window, center(&ElementHandle::find_by_accessible_label(&window, name).next().unwrap()));
    }
    assert_eq!(*picked.borrow(), ["issue"]);
}

/// 說明有好幾行、右邊又有按鈕：每一行都看得到，按鈕留在第一行旁邊
#[test]
fn every_line_of_the_status_shows_beside_its_buttons() {
    let window = pane(360.0);
    let inspector = window.global::<Inspector<'_>>();
    let show = |lines: &[&str]| {
        let rows = vec![TabRow { text: "row".to_owned(), ..TabRow::default() }];
        let corner = vec![Action::new("again", "Again").icon("refresh")];
        let lines = lines.iter().map(|&one| one.to_owned()).collect();
        rows::fill(&inspector, &mut Response { rows, lines, corner, ..Response::default() });
        update_timers_and_animations();
        (place(&window, "Again").1, place(&window, "row").1)
    };
    let (one, three) = (show(&["Branch b"]), show(&["Branch b", "An MR waits", "Cherry-picked"]));
    assert!((one.0 - three.0).abs() < 0.5 && three.1 > one.1 + 10.0, "{one:?} {three:?}");
}

/// 上面有輸入框與按鈕時，說明緊跟在按鈕下面、清單緊跟在說明下面，多的高度全給清單
#[test]
fn the_part_above_the_list_is_only_as_high_as_what_it_holds() {
    let window = pane(304.0);
    let inspector = window.global::<Inspector<'_>>();
    for width in [304.0, 480.0] {
        inspector.set_right_width(width);
        let field = Field { multiline: true, ..Field::text("message", "Message", "") };
        for (lines, areas) in [(vec!["Branch master"], 3), (vec!["Branch master", "An agent is working"], 1)] {
            let row = |text: &str| vec![TabRow { text: text.to_owned(), ..TabRow::default() }];
            let mut found = Response {
                rows: row("No changes"),
                lower: if areas > 1 { row("Branches") } else { Vec::new() },
                bottom: if areas > 1 { row("History") } else { Vec::new() },
                lines: lines.iter().map(|&one| one.to_owned()).collect(),
                commands: vec![Action::new("commit", "Commit"), Action::new("push", "Push")],
                corner: vec![Action::new("again", "Again").icon("refresh")],
                ..Response::default()
            };
            rows::fill(&inspector, &mut found);
            rows::fields(&inspector, vec![field.clone()], Vec::new(), true);
            update_timers_and_animations();
            let (push, again, first) = (place(&window, "Push"), place(&window, "Again"), place(&window, "No changes"));
            assert!(again.1 - (push.1 + push.3) < 12.0, "{width}: {push:?} {again:?}");
            assert!(first.1 - (again.1 + again.3) < 40.0, "{width}: {again:?} {first:?}");
        }
    }
}

/// 選單照最長的項目加寬，不停在最窄把字切掉
#[test]
fn a_menu_is_as_wide_as_its_longest_item() {
    let window = pane(360.0);
    let menu = vec![Action::new("pick", "Cherry-pick onto the current branch…")];
    let rows = vec![TabRow { id: "a".to_owned(), text: "row".to_owned(), menu, ..TabRow::default() }];
    rows::fill(&window.global::<Inspector<'_>>(), &mut Response { rows, ..Response::default() });
    right_click(&window, center(&ElementHandle::find_by_accessible_label(&window, "row").next().unwrap()));
    let list = ElementHandle::find_by_element_type_name(&window, "MenuList").next().unwrap();
    assert!(list.size().width > 200.0, "{:?}", list.size());
}
