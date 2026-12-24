//! 背景任務：點清單上的一列看那一個的內容；看的時候停在結尾，往上捲就不跟著跑。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle as _, LogicalPosition, Model as _, ModelRc, VecModel};

use crate::gui::layout_tests::{HIT, window};
use crate::gui::ui::{AppWindow, Detail, Insight, Inspector, TaskRow, ViewRow};

#[test]
fn a_click_on_a_task_opens_that_one_and_the_heading_still_folds() {
    let window = window();
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    let insight = window.global::<Insight<'_>>();
    let row = |id: &str| TaskRow { id: id.into(), text: format!("Task {id}").into(), ..TaskRow::default() };
    insight.set_tasks(ModelRc::from([row("b1"), TaskRow { doing: "Reading".into(), ..row("a1") }]));
    insight.set_tasks_label("2 running".into());
    insight.set_tasks_open(true);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&opened);
    insight.on_open_task(move |id| seen.borrow_mut().push(id.to_string()));
    let click = |x: f32, y: f32| {
        let (position, button) = (LogicalPosition::new(x, y), PointerEventButton::Left);
        window.window().dispatch_event(WindowEvent::PointerMoved { position });
        window.window().dispatch_event(WindowEvent::PointerPressed { position, button });
        window.window().dispatch_event(WindowEvent::PointerReleased { position, button });
    };
    for name in ["Task b1", "Task a1"] {
        let found = ElementHandle::find_by_accessible_label(&window, name).next().unwrap();
        let (at, size) = (found.absolute_position(), found.size());
        assert!(size.height >= HIT, "{name}: {}", size.height);
        // 靠上緣點：標題列的點擊範圍不能蓋住第一列
        click(at.x + size.width / 2.0, at.y + 2.0);
    }
    assert_eq!(*opened.borrow(), ["b1", "a1"]);
    assert!(insight.get_tasks_open());

    let list = ElementHandle::find_by_accessible_label(&window, "2 running").next().unwrap();
    click(list.absolute_position().x + 40.0, list.absolute_position().y + 16.0);
    assert!(!insight.get_tasks_open());
    assert_eq!(opened.borrow().len(), 2);
}

fn last_line_shown(window: &AppWindow, text: &str) -> bool {
    let height = window.window().size().to_logical(window.window().scale_factor()).height;
    ElementHandle::find_by_element_type_name(window, "CodeText").any(|one| {
        let bottom = one.absolute_position().y + one.size().height;
        one.accessible_value().or_else(|| one.accessible_label()).is_some_and(|shown| shown == text) && bottom <= height
    })
}

#[test]
fn a_growing_output_is_followed_until_the_reader_scrolls_up() {
    let window = window();
    window.set_page(2);
    let inspector = window.global::<Inspector<'_>>();
    let rows = Rc::new(VecModel::default());
    let grow = |count: usize| {
        for _ in 0..count {
            let text = format!("line {}", rows.row_count());
            rows.push(ViewRow { text: text.into(), ..ViewRow::default() });
        }
        inspector.set_view_loaded(inspector.get_view_loaded() + 1);
        for _ in 0..5 {
            mock_elapsed_time(Duration::from_millis(100));
        }
    };
    inspector.set_view_tail(true);
    inspector.set_view_pinned(true);
    inspector.set_view_lines(ModelRc::from(Rc::clone(&rows)));
    grow(300);
    assert!(last_line_shown(&window, "line 299"));
    grow(50);
    assert!(last_line_shown(&window, "line 349"));

    let middle = LogicalPosition::new(700.0, 400.0);
    window.window().dispatch_event(WindowEvent::PointerScrolled { position: middle, delta_x: 0.0, delta_y: 900.0 });
    assert!(!inspector.get_view_pinned());
    grow(50);
    assert!(!last_line_shown(&window, "line 399"));
}
