//! Git 分頁的三區：各佔多高、收合的只佔標題、兩條分隔線真的拖。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle as _, LogicalPosition, LogicalSize};

use super::tabs;
use crate::gui::addons::rows::fill;
use crate::gui::layout_tests::window;
use crate::gui::ui::{AppWindow, Inspector};
use am_plugin::{Response, TabRow};

fn title(text: &str, open: bool) -> TabRow {
    TabRow { id: format!("h:{text}"), text: text.to_owned(), expanded: Some(open), strong: true, ..TabRow::default() }
}

/// 一區：一個標題，展開的底下有 40 列
fn area(name: &str, open: bool) -> Vec<TabRow> {
    let mut rows = vec![title(name, open)];
    let files = if open { 40 } else { 0 };
    rows.extend((0..files).map(|at| TabRow {
        id: format!("{name}{at}"),
        text: format!("{name} {at}"),
        ..TabRow::default()
    }));
    rows
}

struct Stage {
    window: AppWindow,
    /// 放開時送出的兩個百分比
    sent: Rc<RefCell<Vec<(i32, i32)>>>,
}

impl Stage {
    fn new() -> Self {
        let window = window();
        tabs::fill(&window, &tabs::FRONT, &[], "git");
        window.window().set_size(LogicalSize::new(1280.0, 900.0));
        let inspector = window.global::<Inspector<'_>>();
        inspector.set_right_open(true);
        inspector.set_root("/".into());
        inspector.set_right_width(480.0);
        let sent = Rc::new(RefCell::new(Vec::new()));
        let kept = Rc::clone(&sent);
        inspector.on_external_splits_done(move |top, middle| kept.borrow_mut().push((top, middle)));
        Self { window, sent }
    }

    fn show(&self, rows: Vec<TabRow>, lower: Vec<TabRow>, bottom: Vec<TabRow>) {
        let inspector = self.window.global::<Inspector<'_>>();
        fill(&inspector, &mut Response { rows, lower, bottom, split: 40, lower_split: 30, ..Response::default() });
        settle();
    }

    /// 由上到下各區的高度
    fn heights(&self) -> Vec<f32> {
        let lists = ElementHandle::find_by_element_type_name(&self.window, "RowList");
        lists.map(|one| one.size().height).collect()
    }

    /// 把第幾條分隔線往下拖多遠（負的往上）
    fn drag(&self, line: usize, distance: f32) {
        self.pull(line, &[distance], |_| {});
    }

    /// 按住第幾條分隔線，依序移到離按下處這麼遠的地方再放開；每移一次叫一次 `between`
    fn pull(&self, line: usize, stops: &[f32], mut between: impl FnMut(f32)) {
        let found = ElementHandle::find_by_element_type_name(&self.window, "Divider").nth(line).unwrap();
        let start = found.absolute_position();
        let at = |offset: f32| LogicalPosition::new(start.x + 30.0, start.y + 3.0 + offset);
        let button = PointerEventButton::Left;
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerMoved { position: at(0.0) });
        window.dispatch_event(WindowEvent::PointerPressed { position: at(0.0), button });
        for distance in stops {
            window.dispatch_event(WindowEvent::PointerMoved { position: at(*distance) });
            settle();
            between(*distance);
        }
        let last = stops.last().copied().unwrap_or_default();
        window.dispatch_event(WindowEvent::PointerReleased { position: at(last), button });
        settle();
    }

    fn shares(&self) -> (i32, i32) {
        let inspector = self.window.global::<Inspector<'_>>();
        (inspector.get_external_split(), inspector.get_external_lower_split())
    }
}

fn settle() {
    for _ in 0..5 {
        mock_elapsed_time(Duration::from_millis(50));
    }
}

fn close(left: f32, right: f32) -> bool {
    (left - right).abs() < 1.0
}

#[test]
fn each_line_moves_the_areas_next_to_it_and_then_the_one_beyond() {
    let stage = Stage::new();
    stage.show(area("changes", true), area("branches", true), area("history", true));
    let [top, middle, bottom] = stage.heights()[..] else { panic!("{:?}", stage.heights()) };
    let free = top + middle + bottom;
    assert!(close(top, free * 0.4) && close(middle, free * 0.3), "{top} {middle} {bottom}");

    stage.drag(0, free * 0.1);
    let moved = stage.heights();
    assert!(moved[0] > top + 20.0 && moved[1] < middle - 20.0 && close(moved[2], bottom), "{moved:?}");
    assert_eq!(stage.shares(), (50, 20));

    stage.drag(1, free * 0.1);
    let again = stage.heights();
    assert!(close(again[0], moved[0]) && again[1] > moved[1] + 20.0 && again[2] < moved[2] - 20.0, "{again:?}");
    assert_eq!(*stage.sent.borrow(), [(50, 20), (50, 30)]);

    // 拖過頭：緊鄰的到了下限接著推下一區，兩區都到下限才停
    stage.drag(0, 2000.0);
    assert_eq!(stage.shares(), (70, 15));
    stage.drag(1, -2000.0);
    assert_eq!(stage.shares(), (15, 15));
    stage.drag(1, 2000.0);
    assert_eq!(stage.shares(), (15, 70));
    stage.drag(0, -2000.0);
    assert_eq!(stage.shares(), (15, 70));
}

#[test]
fn a_slow_drag_keeps_the_line_under_the_pointer_while_the_tab_is_read_again() {
    let stage = Stage::new();
    let show = || stage.show(area("changes", true), area("branches", true), area("history", true));
    show();
    let before = stage.heights();
    let free: f32 = before.iter().sum();
    // 每次兩三點，往下推過分支的下限，再拖回來
    let far = free * 0.25;
    let down = (0_u8..).map(|step| f32::from(step) * 2.5).take_while(|at| *at < far);
    let mut stops: Vec<f32> = down.collect();
    stops.extend(stops.clone().into_iter().rev().take(40));
    let mut pushed = false;
    stage.pull(0, &stops, |distance| {
        // 定時重讀交回拖之前的比例
        show();
        let now = stage.heights();
        assert!(close(now[0], before[0] + distance), "{distance}: {before:?} {now:?}");
        assert!(now.iter().all(|one| *one > free * 0.149), "{distance}: {now:?}");
        pushed |= now[2] < before[2] - 20.0;
    });
    assert!(pushed, "the history never gave way");
    assert_eq!(stage.sent.borrow().len(), 1);

    // 拖過頭再拖回原處：三區都回到原本的高度
    show();
    for (line, away) in [(0, 2000.0), (0, -2000.0), (1, 2000.0), (1, -2000.0)] {
        stage.pull(line, &[away, 0.0], |_| {});
        let now = stage.heights();
        assert!(now.iter().zip(&before).all(|(now, old)| close(*now, *old)), "{line} {away}: {before:?} {now:?}");
    }
}

#[test]
fn a_drag_ends_when_its_line_goes_away() {
    let stage = Stage::new();
    let show = |split| {
        let inspector = stage.window.global::<Inspector<'_>>();
        let (rows, lower, bottom) = (area("changes", true), area("branches", true), area("history", true));
        fill(&inspector, &mut Response { rows, lower, bottom, split, lower_split: 30, ..Response::default() });
        settle();
    };
    show(40);
    stage.pull(0, &[30.0], |_| {
        // 切到只有一串的分頁再回來
        stage.show(area("changes", true), Vec::new(), Vec::new());
        show(20);
    });
    let heights = stage.heights();
    assert!(close(heights[0], heights.iter().sum::<f32>() * 0.2), "{heights:?}");
}

#[test]
fn a_closed_area_takes_only_its_titles_and_the_others_can_still_be_resized() {
    let stage = Stage::new();
    let closed = vec![title("compare", false), title("Branches", false), title("Stashed", false)];
    stage.show(area("changes", true), closed, area("history", true));
    let [top, middle, bottom] = stage.heights()[..] else { panic!("{:?}", stage.heights()) };
    assert!(close(middle, 98.0), "{middle}");
    // 三個標題都整個看得到
    let line = |name: &str| {
        ElementHandle::find_by_element_type_name(&stage.window, "Line")
            .find(|one| one.accessible_label().as_deref() == Some(name))
            .unwrap()
    };
    let refs = ElementHandle::find_by_element_type_name(&stage.window, "RowList").nth(1).unwrap();
    let last = line("Stashed");
    assert!(last.absolute_position().y + last.size().height <= refs.absolute_position().y + middle + 0.5);
    // 兩個展開的照 40：30 分
    assert!(close(top / (top + bottom), 4.0 / 7.0), "{top} {bottom}");

    for divider in [0, 1] {
        let before = stage.heights();
        stage.drag(divider, 40.0);
        let after = stage.heights();
        assert!(after[0] > before[0] + 20.0 && after[2] < before[2] - 20.0, "{divider}: {before:?} {after:?}");
        assert!(close(after[1], middle), "{divider}: {after:?}");
        assert_eq!(stage.shares().1, 30, "the closed area keeps its share");
    }

    // 兩區收合：剩下那一區拿走全部，沒有線能拖
    stage.show(vec![title("changes", false)], vec![title("Branches", false)], area("history", true));
    let sent = stage.sent.borrow().len();
    let before = (stage.heights(), stage.shares());
    assert!(close(before.0[0], 30.0) && close(before.0[1], 30.0) && before.0[2] > 500.0, "{before:?}");
    stage.drag(0, 60.0);
    stage.drag(1, 60.0);
    assert_eq!((stage.heights(), stage.shares()), before);
    assert_eq!(stage.sent.borrow().len(), sent, "a line that cannot be dragged sends nothing");
}

#[test]
fn dragging_a_line_keeps_each_list_where_it_was_scrolled() {
    let stage = Stage::new();
    let show = || stage.show(area("changes", true), area("branches", true), area("history", true));
    show();
    let list = |at: usize| ElementHandle::find_by_element_type_name(&stage.window, "RowList").nth(at).unwrap();
    let start = list(2).absolute_position();
    let position = LogicalPosition::new(start.x + 30.0, start.y + 40.0);
    stage.window.window().dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y: -300.0 });
    settle();
    // 那一列離第三串的上緣多遠
    let place = || {
        let row = ElementHandle::find_by_element_type_name(&stage.window, "Line")
            .find(|one| one.accessible_label().as_deref() == Some("history 15"))
            .unwrap();
        row.absolute_position().y - list(2).absolute_position().y
    };
    let before = place();
    assert!(before < 200.0, "the list did not scroll: {before}");
    stage.drag(1, -60.0);
    // 定時重讀
    show();
    assert!(close(place(), before), "{before} -> {}", place());
}

#[test]
fn a_tab_with_two_lists_is_laid_out_as_before() {
    let stage = Stage::new();
    stage.show(area("changes", true), area("history", true), Vec::new());
    let [top, lower] = stage.heights()[..] else { panic!("{:?}", stage.heights()) };
    assert!(close(top, (top + lower) * 0.4), "{top} {lower}");
    let free = top + lower;
    stage.pull(0, &[10.0, 11.0, 13.0], |distance| assert!(close(stage.heights()[0], top + distance), "{distance}"));
    for (far, share) in [(2000.0, 0.8), (-2000.0, 0.2)] {
        stage.drag(0, far);
        assert!(close(stage.heights()[0], free * share), "{far}: {:?}", stage.heights());
    }
    stage.show(area("changes", true), vec![title("history", false)], Vec::new());
    assert!(close(stage.heights()[1], 28.0), "{:?}", stage.heights());
}

#[test]
fn a_short_window_still_leaves_every_area_its_least_height() {
    let stage = Stage::new();
    stage.window.window().set_size(LogicalSize::new(1280.0, 360.0));
    let show = |split, lower_split| {
        let inspector = stage.window.global::<Inspector<'_>>();
        let (rows, lower, bottom) = (area("changes", true), area("branches", true), area("history", true));
        fill(&inspector, &mut Response { rows, lower, bottom, split, lower_split, ..Response::default() });
        settle();
        stage.heights()
    };
    for (split, lower_split) in [(70, 15), (15, 70)] {
        let heights = show(split, lower_split);
        let free: f32 = heights.iter().sum();
        assert!((160.0..300.0).contains(&free), "the window is not short enough to matter: {free}");
        assert!(heights.iter().all(|one| *one >= 51.5), "{split}/{lower_split}: {heights:?}");
    }
    // 線從畫面上的位置開始動，沒有拖了沒反應的一段
    let before = show(15, 70);
    stage.pull(0, &[4.0, 9.0], |distance| assert!(close(stage.heights()[0], before[0] + distance), "{distance}"));
}

#[test]
fn shares_that_are_not_given_stay_as_they_are() {
    let stage = Stage::new();
    stage.show(area("changes", true), area("branches", true), area("history", true));
    stage.drag(0, 40.0);
    let dragged = stage.shares();
    assert_ne!(dragged, (40, 30));
    let inspector = stage.window.global::<Inspector<'_>>();
    let (rows, lower, bottom) = (area("changes", true), area("branches", true), area("history", true));
    fill(&inspector, &mut Response { rows, lower, bottom, ..Response::default() });
    assert_eq!(stage.shares(), dragged);
}
