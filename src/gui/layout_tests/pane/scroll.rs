//! 自己畫的捲動指示：長清單只做看得到的列、拖得動；與輸入框的光暈不超出框。

use am_plugin::{Field, Response, TabRow};
use i_slint_backend_testing::ElementHandle;
use slint::platform::update_timers_and_animations;
use slint::{ComponentHandle as _, LogicalPosition};

use super::give;
use crate::gui::layout_tests::find::{click, drag};
use crate::gui::layout_tests::window;
use crate::gui::ui::{AppWindow, Inspector};

fn pane() -> AppWindow {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(360.0);
    inspector.set_root("/".into());
    inspector.set_external_tab("heavy".into());
    window
}

#[test]
fn a_long_list_only_makes_the_rows_in_sight_and_its_bar_can_be_dragged() {
    let window = pane();
    let rows = (0..5000).map(|at| TabRow { text: format!("row {at}"), ..TabRow::default() }).collect();
    give(&window, &mut Response { rows, ..Response::default() });
    update_timers_and_animations();
    let shown = || ElementHandle::find_by_element_type_name(&window, "Entry").collect::<Vec<_>>();
    let made = shown().len();
    assert!((5..200).contains(&made), "{made} rows were made");

    let list = ElementHandle::find_by_element_type_name(&window, "RowList").next().unwrap();
    let (at, size) = (list.absolute_position(), list.size());
    let top = LogicalPosition::new(at.x + size.width - 4.0, at.y + 8.0);
    drag(&window, top, LogicalPosition::new(top.x, at.y + size.height));
    update_timers_and_animations();
    let listed = |label: &str| ElementHandle::find_by_accessible_label(&window, label).count() > 0;
    assert!(listed("row 4999") && !listed("row 0"), "dragging the bar down did not reach the end");
    assert!(shown().len() < 200);
}

#[test]
fn the_glow_of_a_field_stays_inside_it() {
    let window = pane();
    let fields =
        vec![Field::text("one", "One line", ""), Field { multiline: true, ..Field::text("many", "Many lines", "") }];
    super::fields(&window, fields, Vec::new(), true);
    update_timers_and_animations();
    let edge = window.window().size().to_logical(window.window().scale_factor()).width - 360.0;
    for kind in ["TextField", "TextArea"] {
        let field = ElementHandle::find_by_element_type_name(&window, kind)
            .find(|one| one.absolute_position().x > edge && one.size().width > 100.0)
            .unwrap_or_else(|| panic!("no {kind}"));
        let (at, size) = (field.absolute_position(), field.size());
        click(&window, LogicalPosition::new(at.x + 20.0, at.y + 14.0));
        update_timers_and_animations();
        let rings = field.query_descendants().match_inherits("FocusRing").find_all();
        let [ring] = <[_; 1]>::try_from(rings).unwrap_or_else(|found| panic!("{kind}: {} rings", found.len()));
        let (ring_at, ring_size) = (ring.absolute_position(), ring.size());
        assert!(ring_at.x >= at.x && ring_at.y >= at.y, "{kind}");
        assert!(ring_at.x + ring_size.width <= at.x + size.width, "{kind}");
        assert!(ring_at.y + ring_size.height <= at.y + size.height, "{kind}");
    }
}
