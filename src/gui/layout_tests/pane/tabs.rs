//! 右側欄的分頁列：露在外面的都看得到，收起來的在「⋯」裡，放不下時「⋯」與收合按鈕照樣點得到。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::{WindowEvent, update_timers_and_animations};
use slint::{ComponentHandle as _, LogicalPosition, LogicalSize, Model as _, ModelRc, VecModel};

use super::change;
use crate::gui::addons::tab::order::{bind_moving, spelled};
use crate::gui::layout_tests::find::{center, click, drag, hold, named, release};
use crate::gui::layout_tests::{HIT, window};
use crate::gui::ui::{AppWindow, ExternalAction, Inspector, Pane, PaneDrag, TabEntry};
use crate::model::panel::TabRow;
use crate::model::plugins::icon;

pub(in crate::gui::layout_tests) const FRONT: [(&str, &str); 7] = [
    ("files", "Files"),
    ("search", "Search"),
    ("git", "Git"),
    ("github", "GitHub"),
    ("todo", "To-do"),
    ("approval", "Approvals"),
    ("devices", "Devices"),
];
const TUCKED: [(&str, &str); 5] = [
    ("quick", "Commands"),
    ("heavy", "Queue"),
    ("bookmarks", "Bookmarks"),
    ("memory", "Memory"),
    ("snapshots", "Changes"),
];

/// 照 `src/gui/addons/tab/bar.rs` 填分頁列
pub(in crate::gui::layout_tests) fn fill(
    window: &AppWindow,
    front: &[(&str, &str)],
    tucked: &[(&str, &str)],
    current: &str,
) {
    let entries = |tabs: &[(&str, &str)], shown: bool| {
        tabs.iter()
            .map(|(id, name)| TabEntry {
                id: (*id).into(),
                title: (*name).into(),
                icon: icon(id).into(),
                front: shown,
                approvals: *id == "approval",
            })
            .collect::<Vec<_>>()
    };
    let model = |all: Vec<TabEntry>| ModelRc::new(VecModel::from(all));
    let inspector = window.global::<Inspector<'_>>();
    let title = front.iter().find(|(id, _)| *id == current).map_or("", |(_, name)| name);
    inspector.set_tabs(model(entries(front, true)));
    inspector.set_tucked_tabs(model(entries(tucked, false)));
    inspector.set_all_tabs(model([entries(front, true), entries(tucked, false)].concat()));
    inspector.set_tab_names(front.iter().map(|(_, name)| *name).collect::<String>().into());
    inspector.set_tab_title(title.into());
    inspector.set_approvals_tucked(tucked.iter().any(|(id, _)| *id == "approval"));
    inspector.set_external_tab(current.into());
}

fn labelled(window: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label).last().unwrap_or_else(|| panic!("no {label}"))
}

/// 每個分頁都在「⋯」左邊、點得到；回傳有幾個帶名稱
fn with_names(window: &AppWindow, width: f32) -> usize {
    window.global::<Inspector<'_>>().set_right_width(width);
    let edge = labelled(window, "More tabs").absolute_position().x;
    let toggle = labelled(window, "Collapse right sidebar");
    let right = window.window().size().to_logical(window.window().scale_factor()).width;
    assert!(edge + HIT <= toggle.absolute_position().x, "{width}");
    assert!(toggle.absolute_position().x + toggle.size().width <= right, "{width}");
    let found: Vec<_> = ElementHandle::find_by_element_type_name(window, "TabButton").collect();
    for tab in &found {
        let end = tab.absolute_position().x + tab.size().width;
        let label = tab.accessible_label();
        assert!(end <= edge && tab.size().width >= HIT, "{label:?} ends at {end}/{edge} in a pane of {width}");
    }
    found.iter().filter(|tab| !tab.query_descendants().match_inherits("Text").find_all().is_empty()).count()
}

fn dots(element: &ElementHandle) -> usize {
    element.query_descendants().match_inherits("Dot").find_all().len()
}

fn wide() -> AppWindow {
    let window = window();
    window.window().set_size(LogicalSize::new(1800.0, 800.0));
    window.global::<Inspector<'_>>().set_right_open(true);
    window
}

#[test]
fn the_tabs_in_the_row_fit_and_the_rest_is_one_click_away() {
    let window = wide();
    fill(&window, &FRONT, &TUCKED, "git");
    // 放得下時全部有名稱；預設寬度只有選到的有，最窄時七顆連選到的也只剩圖示
    for (width, names) in [(640.0, 7), (360.0, 1), (304.0, 0)] {
        assert_eq!(with_names(&window, width), names, "{width}");
    }
    // 從「⋯」打開的多一個
    let visiting = [&FRONT[..], &[("bookmarks", "Bookmarks")]].concat();
    fill(&window, &visiting, &TUCKED, "bookmarks");
    // 最窄時名稱放不下，只剩圖示
    for (width, names) in [(360.0, 1), (304.0, 0)] {
        assert_eq!(with_names(&window, width), names, "{width}");
    }

    // 全部都露出來也不會把「⋯」擠掉（分頁本身左右捲）
    fill(&window, &[&FRONT[..], &TUCKED[..], &[("gitlab", "GitLab")]].concat(), &[], "git");
    with_names(&window, 450.0);
    window.global::<Inspector<'_>>().set_right_width(304.0);
    let more = labelled(&window, "More tabs");
    assert!(more.absolute_position().x + HIT <= labelled(&window, "Collapse right sidebar").absolute_position().x);
}

#[test]
fn something_waiting_is_marked_once_where_it_can_be_opened() {
    let window = wide();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_approvals(3);
    fill(&window, &FRONT, &TUCKED, "git");
    assert_eq!(dots(&labelled(&window, "Approvals (3 waiting for you)")), 1);
    assert_eq!(dots(&labelled(&window, "More tabs")), 0);
    fill(&window, &FRONT[..5], &[&TUCKED[..], &FRONT[5..]].concat(), "git");
    assert_eq!(dots(&labelled(&window, "More tabs (3 waiting for you)")), 1);
    let tabs: Vec<_> = ElementHandle::find_by_element_type_name(&window, "TabButton").collect();
    assert_eq!((tabs.len(), tabs.iter().map(dots).sum::<usize>()), (5, 0));
}

#[test]
fn a_tucked_tab_opens_from_the_menu_and_can_be_put_in_the_row() {
    let window = wide();
    fill(&window, &FRONT, &TUCKED, "git");
    let done = Rc::new(RefCell::new(Vec::new()));
    let inspector = window.global::<Inspector<'_>>();
    let opened = Rc::clone(&done);
    inspector.on_external_select(move |id| opened.borrow_mut().push(id.to_string()));
    let changed = Rc::clone(&done);
    inspector.on_tab_front(move |id, front| changed.borrow_mut().push(format!("{id} {front}")));
    let press = |label: &str| {
        // 裡面的文字也叫這個名字，外層的先找到
        ElementHandle::find_by_accessible_label(&window, label).next().unwrap().invoke_accessible_default_action();
        update_timers_and_animations();
    };
    press("More tabs");
    press("Memory");
    assert_eq!(ElementHandle::find_by_accessible_label(&window, "Memory").count(), 0, "選了就關掉");
    press("More tabs");
    press("Choose which to show…");
    press("Queue");
    press("Memory");
    assert_eq!(*done.borrow(), ["memory", "heavy true", "memory true"]);
}

#[test]
fn tabs_are_reordered_by_dragging_them_in_the_chooser() {
    let window = wide();
    fill(&window, &FRONT, &TUCKED[..1], "git");
    let done = Rc::new(RefCell::new(Vec::new()));
    let inspector = window.global::<Inspector<'_>>();
    let placed = Rc::clone(&done);
    inspector.on_tab_placed(move |id, other, after| {
        placed.borrow_mut().push(format!("{id} {} {other}", if after { ">" } else { "<" }));
    });
    let changed = Rc::clone(&done);
    inspector.on_tab_front(move |id, front| changed.borrow_mut().push(format!("{id} {front}")));
    for label in ["More tabs", "Choose which to show…"] {
        ElementHandle::find_by_accessible_label(&window, label).next().unwrap().invoke_accessible_default_action();
        update_timers_and_animations();
    }
    let rows: Vec<_> = ElementHandle::find_by_element_type_name(&window, "ChoiceRow").collect();
    assert_eq!(rows.len(), FRONT.len() + 1);
    // 量到的是小視窗裡的座標；它靠右貼在「⋯」下面
    let more = labelled(&window, "More tabs");
    let (shown, size) = (more.absolute_position(), more.size());
    let corner = (shown.x + size.width - 220.0, shown.y + size.height + 4.0);
    let middle = |at: usize| {
        let inside = center(&rows[at]);
        LogicalPosition::new(corner.0 + inside.x, corner.1 + inside.y)
    };
    let near = |at: usize, down: f32| LogicalPosition::new(middle(at).x, middle(at).y + down);
    // 原地放開是勾選，不是移動
    click(&window, middle(1));
    // 往上、往下、放回原位
    drag(&window, middle(4), near(1, -10.0));
    drag(&window, middle(0), near(3, 10.0));
    drag(&window, middle(2), near(2, 10.0));
    drag(&window, middle(7), near(0, -60.0));
    assert_eq!(*done.borrow(), ["search false", "todo < search", "files > github", "quick < files"]);
}

/// 記下點了哪些、移了哪些
fn recorded(window: &AppWindow) -> Rc<RefCell<Vec<String>>> {
    let done = Rc::new(RefCell::new(Vec::new()));
    let opened = Rc::clone(&done);
    window.global::<Inspector<'_>>().on_external_select(move |id| opened.borrow_mut().push(id.to_string()));
    let moved = Rc::clone(&done);
    bind_moving(window, move |change| {
        // 放進這一排的都會再說一次露在外面
        if !matches!(change, TabRow::Front { .. }) {
            moved.borrow_mut().push(spelled(&change));
        }
    });
    done
}

/// 正在看只有這一個功能的分頁；回傳它標題列的中間
fn only(window: &AppWindow, name: &str) -> LogicalPosition {
    let inspector = window.global::<Inspector<'_>>();
    let tab = inspector.get_tabs().iter().find(|one| one.title == name).unwrap();
    let pane = Pane { id: tab.id.clone(), title: tab.title.clone(), open: true, weight: 1.0, ..Pane::default() };
    inspector.set_root("/".into());
    inspector.set_external_tab(tab.id);
    inspector.set_panes(ModelRc::new(VecModel::from(vec![pane])));
    update_timers_and_animations();
    center(&ElementHandle::find_by_element_type_name(window, "PaneTitle").next().unwrap())
}

/// 分頁上某個比例的位置（0 是左緣、1 是右緣）
fn on_tab(window: &AppWindow, label: &str, part: f32) -> LogicalPosition {
    let tab = named(window, "TabButton", label).remove(0);
    let (at, size) = (tab.absolute_position(), tab.size());
    LogicalPosition::new(size.width.mul_add(part, at.x), at.y + size.height / 2.0)
}

/// 落點的標記在哪裡：兩個分頁之間的線，或疊進去的框
fn marks(window: &AppWindow) -> Vec<f32> {
    let line = ElementHandle::find_by_element_id(window, "RowTab::mark");
    let found = line.chain(ElementHandle::find_by_element_id(window, "RowTab::joined"));
    found.map(|one| one.absolute_position().x + one.size().width / 2.0).collect()
}

#[test]
fn dragging_a_title_moves_its_tab_and_the_tab_itself_only_opens() {
    let window = wide();
    let visiting = [&FRONT[..], &[("memory", "Memory")]].concat();
    fill(&window, &visiting, &TUCKED, "git");
    let inspector = window.global::<Inspector<'_>>();
    let rows: Vec<_> = inspector.get_tabs().iter().map(|one| TabEntry { front: one.id != "memory", ..one }).collect();
    inspector.set_tabs(ModelRc::new(VecModel::from(rows)));
    let done = recorded(&window);
    // 寬的有名稱、每個不一樣寬；窄的只有圖示
    for width in [640.0, 304.0] {
        inspector.set_right_width(width);
        update_timers_and_animations();
        let cases = [
            ("Files", "Git", 0.8, "files > git"),
            ("Files", "Git", 0.2, "files > search"),
            ("To-do", "Search", 0.2, "todo < search"),
            ("To-do", "Files", 0.8, "todo < search"),
            ("To-do", "Files", 0.2, "todo < files"),
            // 中間三分之一是疊進那個分頁
            ("Files", "To-do", 0.5, "files whole + todo"),
            // 固定的不會排到暫時露出來的後面；暫時露出來的拖進來就固定
            ("Files", "Memory", 0.8, "files > devices"),
            ("Memory", "Files", 0.2, "memory < files"),
            ("Memory", "Memory", 0.8, ""),
            ("Devices", "Files", 0.2, "devices < files"),
            // 放回原來的位置
            ("Git", "Search", 0.8, ""),
            ("Git", "GitHub", 0.2, ""),
        ];
        for (from, over, part, expected) in cases {
            let start = only(&window, from);
            let target = on_tab(&window, over, part);
            hold(&window, start, target);
            update_timers_and_animations();
            assert_eq!(marks(&window).len(), usize::from(!expected.is_empty()), "{from} on {over} {part}: {width}");
            release(&window, target);
            let found = done.take();
            assert_eq!(found.join(", "), expected, "{from} on {over} {part}: {width}");
            assert_eq!(marks(&window), Vec::<f32>::new());
        }
        // 標題列手抖不算拖；頁籤怎麼移都不會拖起來，放開還在上面就是點選
        let bar = only(&window, "To-do");
        let held = on_tab(&window, "To-do", 0.5);
        for (start, far, opened) in [(bar, 4.0, &[][..]), (held, 8.0, &["todo"])] {
            let near = LogicalPosition::new(start.x + far, start.y);
            hold(&window, start, near);
            update_timers_and_animations();
            assert_eq!((window.global::<PaneDrag<'_>>().get_id().as_str(), marks(&window).len()), ("", 0));
            release(&window, near);
            assert_eq!(done.take(), opened, "{width}");
        }
    }
}

#[test]
fn the_mark_is_in_the_gap_and_leaving_the_window_cancels() {
    let window = wide();
    fill(&window, &FRONT, &TUCKED, "git");
    window.global::<Inspector<'_>>().set_right_width(640.0);
    let done = recorded(&window);
    let start = only(&window, "Files");
    let target = on_tab(&window, "GitHub", 0.8);
    hold(&window, start, target);
    update_timers_and_animations();
    let gap = f32::midpoint(on_tab(&window, "GitHub", 1.0).x, on_tab(&window, "To-do", 0.0).x);
    let found = marks(&window);
    assert!(found.len() == 1 && (found[0] - gap).abs() < 0.6, "{found:?} / {gap}");
    // 指標離開視窗：取消，沒有移也沒有點
    window.window().dispatch_event(WindowEvent::PointerExited);
    release(&window, target);
    assert_eq!((marks(&window).len(), done.take().len()), (0, 0));
}

/// 放不下時分頁列可以左右捲：拖曳仍然是換順序，拖到右緣自己捲過去
#[test]
fn dragging_works_when_the_row_is_wider_than_the_pane() {
    let window = wide();
    let all = [&FRONT[..], &TUCKED[..], &[("gitlab", "GitLab"), ("notes", "Notes"), ("tasks", "Tasks")]].concat();
    fill(&window, &all, &[], "files");
    window.global::<Inspector<'_>>().set_right_width(304.0);
    update_timers_and_animations();
    let edge = labelled(&window, "More tabs").absolute_position().x;
    // 捲到外面的分頁找不到
    let last = || ElementHandle::find_by_accessible_label(&window, "Tasks").count();
    assert_eq!(last(), 0, "放得下就測不到捲動");
    let done = recorded(&window);
    let start = only(&window, "Search");
    let target = on_tab(&window, "To-do", 0.8);
    hold(&window, start, target);
    update_timers_and_animations();
    release(&window, target);
    assert_eq!(done.take(), ["search > todo"]);

    let right = LogicalPosition::new(edge - 4.0, target.y);
    hold(&window, start, right);
    update_timers_and_animations();
    for _ in 0..100 {
        mock_elapsed_time(Duration::from_millis(16));
    }
    assert_ne!(last(), 0);
    release(&window, right);
    assert_eq!(done.take(), ["search > tasks"]);
}

/// 點了之後亮哪一顆只看資料：自己先亮的話，換回來時會有兩顆一起亮
#[test]
fn only_the_chosen_chip_is_lit_after_switching_back_and_forth() {
    let window = window();
    let page = window.global::<Inspector<'_>>();
    page.set_right_open(true);
    page.set_right_width(480.0);
    page.set_root("/".into());
    page.set_external_tab("snapshots".into());
    let chips = |chosen: usize| -> Vec<ExternalAction> {
        let chip = |(at, title): (usize, &str)| ExternalAction {
            id: title.into(),
            title: title.into(),
            checked: at == chosen,
            ..ExternalAction::default()
        };
        ["Session", "#42"].into_iter().enumerate().map(chip).collect()
    };
    let rows = Rc::new(VecModel::from(chips(1)));
    change(&window, |pane| pane.toggles = ModelRc::from(Rc::clone(&rows)));
    let shown = Rc::clone(&rows);
    page.on_external_act(move |_, _, id| {
        for (at, one) in chips(usize::from(id == "#42")).into_iter().enumerate() {
            shown.set_row_data(at, one);
        }
    });
    let find = |label: &str| named(&window, "ToggleChip", label).remove(0);
    for (label, other) in [("Session", "#42"), ("#42", "Session"), ("Session", "#42")] {
        click(&window, center(&find(label)));
        assert_eq!(
            (find(label).accessible_checked(), find(other).accessible_checked()),
            (Some(true), Some(false)),
            "{label}"
        );
    }
}
