//! 排隊清單：滑過看全文、選取、拖曳。用測試後端送真的滑鼠與鍵盤事件。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle as _, LogicalPosition, Model as _, SharedString};

use crate::gui::layout_tests::find::{center, choose_at, click, drag, hold, release};
use crate::gui::layout_tests::window;
use crate::gui::main::queue;
use crate::gui::ui::{AppWindow, Detail, QueuePick, QueuedMessage};

fn message(text: &str) -> QueuedMessage {
    QueuedMessage { summary: text.into(), text: text.into(), ..QueuedMessage::default() }
}

fn show(window: &AppWindow, texts: &[&str]) {
    let rows = texts.iter().map(|text| message(text)).collect();
    let id = SharedString::from("a");
    let queued = queue::keep(window, &id, rows);
    window.set_detail(Detail { id, queued, ..Detail::default() });
}

fn started(texts: &[&str]) -> AppWindow {
    let window = window();
    queue::bind_picking(&window);
    show(&window, texts);
    window
}

fn row(window: &AppWindow, index: usize) -> LogicalPosition {
    center(&ElementHandle::find_by_element_type_name(window, "QueuedRow").nth(index).unwrap())
}

fn select(window: &AppWindow, index: usize, held: Option<Key>) {
    if let Some(key) = held {
        window.window().dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    }
    click(window, row(window, index));
    if let Some(key) = held {
        window.window().dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    }
}

fn selected(window: &AppWindow) -> String {
    window.get_detail().queued.iter().filter(|row| row.selected).map(|row| row.text.to_string()).collect()
}

/// 批次按鈕有幾顆（選取列上的；標題列的按鈕是同一種元件，照名稱分）
fn buttons(window: &AppWindow) -> usize {
    ElementHandle::find_by_element_type_name(window, "NavButton")
        .filter(|one| one.accessible_label().is_some_and(|label| label == "Merge" || label == "Delete"))
        .count()
}

#[test]
fn command_and_shift_clicks_select_and_show_the_batch_buttons() {
    let window = started(&["甲", "乙", "丙", "丁"]);
    assert_eq!(buttons(&window), 0);
    select(&window, 1, Some(Key::Control));
    assert_eq!((selected(&window).as_str(), buttons(&window)), ("乙", 2));
    select(&window, 3, Some(Key::Shift));
    assert_eq!(selected(&window), "乙丙丁");
    select(&window, 2, Some(Key::Control));
    assert_eq!(selected(&window), "乙丁");
    // 重讀：後面多一則、最前面的送出去，選取都跟著；換了順序就取消
    show(&window, &["甲", "乙", "丙", "丁", "戊"]);
    show(&window, &["乙", "丙", "丁", "戊"]);
    assert_eq!(selected(&window), "乙丁");
    show(&window, &["丙", "乙", "丁", "戊"]);
    assert_eq!((selected(&window).as_str(), buttons(&window)), ("", 0));
    select(&window, 0, Some(Key::Control));
    select(&window, 1, None);
    assert_eq!(selected(&window), "");
}

#[test]
fn dragging_a_row_reports_where_it_lands_and_does_not_select() {
    let window = started(&["甲", "乙", "丙", "丁"]);
    let drops = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&drops);
    window.global::<QueuePick<'_>>().on_dropped(move |index, gap| seen.borrow_mut().push((index, gap)));
    let half = |index: usize, offset: f32| {
        let at = row(&window, index);
        LogicalPosition::new(at.x, at.y + offset)
    };
    drag(&window, row(&window, 0), half(2, 10.0));
    drag(&window, row(&window, 3), half(0, -10.0));
    drag(&window, row(&window, 1), half(3, 200.0));
    assert_eq!(*drops.borrow(), [(0, 3), (3, 0), (1, 4)]);
    assert_eq!(selected(&window), "");
    // 拖到一半最前面的送出去了：這次拖曳作廢
    let (from, to) = (row(&window, 1), row(&window, 2));
    hold(&window, from, to);
    show(&window, &["乙", "丙", "丁"]);
    release(&window, to);
    assert_eq!(drops.borrow().len(), 3);
}

#[test]
fn resting_on_a_row_shows_the_whole_message() {
    let long = "很長的內容 ".repeat(400);
    let window = started(&["甲", &long]);
    let card = || {
        let found = ElementHandle::find_by_element_id(&window, "QueuePreview::card").next();
        // 看不見的元件找不到
        found.map_or((0.0, 0.0), |one| (one.absolute_position().y, one.size().height))
    };
    let rest = |position: LogicalPosition, time: u64| {
        window.window().dispatch_event(WindowEvent::PointerMoved { position });
        mock_elapsed_time(Duration::from_millis(time));
    };
    rest(row(&window, 1), 100);
    assert_eq!(card().1, 0.0);
    rest(row(&window, 1), 400);
    let (top, height) = card();
    let list = ElementHandle::find_by_element_type_name(&window, "QueuedList").next().unwrap();
    assert_eq!(window.global::<QueuePick<'_>>().get_shown(), 1);
    assert!(height > 200.0 && top >= 0.0 && top + height <= list.absolute_position().y, "{top}+{height}");
    // 經過第一列移到卡片上：還是同一則，停多久都在
    rest(row(&window, 0), 50);
    rest(LogicalPosition::new(row(&window, 0).x, top + height / 2.0), 2000);
    assert_eq!((window.global::<QueuePick<'_>>().get_shown(), card()), (1, (top, height)));
    rest(LogicalPosition::new(5.0, 5.0), 400);
    assert_eq!(card().1, 0.0);
}

#[test]
fn several_messages_fold_into_one_line() {
    let window = started(&["甲", "乙", "丙"]);
    let height = || ElementHandle::find_by_element_type_name(&window, "QueuedList").next().unwrap().size().height;
    let folds = || ElementHandle::find_by_element_type_name(&window, "FoldLine").count();
    let rows = || ElementHandle::find_by_element_type_name(&window, "QueuedRow").count();
    let pick = window.global::<QueuePick<'_>>();
    let shown = window.as_weak();
    pick.on_fold(move |collapsed| shown.unwrap().global::<QueuePick<'_>>().set_collapsed(collapsed));
    let open = height();
    for line in ElementHandle::find_by_element_type_name(&window, "FoldLine") {
        line.invoke_accessible_default_action();
    }
    assert!(pick.get_collapsed() && height() < 40.0 && open > 100.0, "{open} -> {}", height());
    // 收起來時看不到其他則
    assert_eq!((rows(), folds()), (0, 1));
    // 剩一則就直接顯示那一則，不必展開
    show(&window, &["丙"]);
    assert_eq!((rows(), folds()), (1, 0));
}

#[test]
fn the_list_is_updated_in_place() {
    let window = started(&["甲", "乙"]);
    let before = window.get_detail().queued;
    show(&window, &["甲", "乙", "丙"]);
    assert!(before == window.get_detail().queued, "a new list would break a drag half way");
}

#[test]
fn a_long_list_starts_at_its_first_row_and_scrolls_while_dragging() {
    let window = started(&["甲", "乙", "丙", "丁", "戊", "己", "庚", "辛"]);
    let drops = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&drops);
    window.global::<QueuePick<'_>>().on_dropped(move |index, gap| seen.borrow_mut().push((index, gap)));
    let list = ElementHandle::find_by_element_type_name(&window, "QueuedList").next().unwrap();
    let first = ElementHandle::find_by_element_type_name(&window, "QueuedRow").next().unwrap();
    let fold = ElementHandle::find_by_element_type_name(&window, "FoldLine").next().unwrap();
    let below = fold.absolute_position().y + fold.size().height;
    assert_eq!(first.absolute_position().y - below, 6.0);
    assert!(below > list.absolute_position().y);
    let from = row(&window, 0);
    let to = LogicalPosition::new(from.x, row(&window, 3).y + 12.0);
    hold(&window, from, to);
    // 停在下緣：清單自己往下捲，落點跟著往後
    for _ in 0..100 {
        mock_elapsed_time(Duration::from_millis(16));
    }
    release(&window, to);
    assert_eq!(*drops.borrow(), [(0, 8)]);
}

#[test]
fn the_menu_of_a_row_sends_that_message_right_away() {
    let window = started(&["甲", "乙", "丙"]);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&asked);
    window
        .global::<QueuePick<'_>>()
        .on_interrupt(move |position, text| seen.borrow_mut().push((position, text.to_string())));
    choose_at(&window, row(&window, 1), "Send this now");
    window.set_detail(Detail { running: true, ..window.get_detail() });
    choose_at(&window, row(&window, 2), "Interrupt and send this now");
    assert_eq!(*asked.borrow(), [(2, "乙".to_owned()), (3, "丙".to_owned())]);
    assert_eq!(selected(&window), "");
    // 開在終端機裡：那邊正在用，沒有選單
    window.set_detail(Detail { running: false, in_terminal: true, ..window.get_detail() });
    let at = row(&window, 0);
    let button = PointerEventButton::Right;
    window.window().dispatch_event(WindowEvent::PointerPressed { position: at, button });
    window.window().dispatch_event(WindowEvent::PointerReleased { position: at, button });
    mock_elapsed_time(Duration::from_millis(50));
    assert_eq!(ElementHandle::find_by_accessible_label(&window, "Send this now").count(), 0);
}
