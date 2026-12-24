//! 快速指令的表單：選項最多的時候，最窄的側欄也放得下。

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use am_plugin::{Method, Plugin as _, Query};
use i_slint_backend_testing::ElementHandle;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle as _, LogicalPosition, Model as _};

use crate::actions::Context;
use crate::gui::addons::rows;
use crate::gui::addons::tabs::quick::Commands;
use crate::gui::layout_tests::{HIT, window};
use crate::gui::ui::Inspector;

fn ask(plugin: &mut Commands, directory: &Path, action: &str) -> am_plugin::Response {
    let query = Query { directory: Some(directory.to_path_buf()), action: Some(action.to_owned()), ..Query::default() };
    plugin.call(Method::Tab, &query).unwrap()
}

#[test]
fn every_option_of_the_quick_command_form_fits_the_narrowest_pane() {
    let window = window();
    let root = tempfile::tempdir().unwrap();
    let mut plugin = Commands::new(Context::at(root.path()));
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(304.0);
    inspector.set_root("/".into());
    inspector.set_external_tab("quick".into());
    ask(&mut plugin, root.path(), "new");
    ask(&mut plugin, root.path(), "form:schedule");
    let inside = |edge: f32, name: &str| -> Vec<ElementHandle> {
        let left = ElementHandle::find_by_element_type_name(&window, "ExternalPane").next().unwrap();
        let from = left.absolute_position().x;
        let found =
            ElementHandle::find_by_element_type_name(&window, name).filter(|one| one.absolute_position().x >= from);
        found
            .inspect(|one| {
                let end = one.absolute_position().x + one.size().width;
                assert!(
                    end <= edge + 0.5 && one.size().width >= HIT,
                    "{name} {:?}: {end}/{edge}",
                    one.accessible_label()
                );
            })
            .collect()
    };
    // 各種類的勾選框（含排程與補跑）、輸入框（名稱、逾時…加上 cron 五欄）
    for (kind, checks, inputs) in [("terminal", 3, 7), ("background", 5, 9), ("prompt", 3, 7)] {
        let mut response = ask(&mut plugin, root.path(), &format!("form:kind:{kind}"));
        rows::fill(&inspector, &mut response);
        rows::fields(&inspector, response.fields, response.below, true);
        let pane = ElementHandle::find_by_element_type_name(&window, "ExternalPane").next().unwrap();
        let edge = pane.absolute_position().x + pane.size().width;
        assert_eq!(inside(edge, "ToggleChip").len(), 3, "{kind}");
        assert_eq!(inside(edge, "Check").len(), checks, "{kind}");
        assert_eq!(inside(edge, "TextField").len(), inputs, "{kind}");
        // 由上到下：勾選框、名稱、排程、同一行的新增與取消
        let buttons = inside(edge, "ActionButton");
        let place = |label: &str| {
            let found = buttons.iter().find(|one| one.accessible_label().is_some_and(|text| text == label));
            found.unwrap().absolute_position()
        };
        let (add, cancel) = (place("Add"), place("Cancel"));
        assert!((add.y - cancel.y).abs() < 0.5 && add.x < cancel.x, "{kind}");
        let mut boxes: Vec<(f32, String)> = inside(edge, "Check")
            .iter()
            .map(|one| (one.absolute_position().y, one.accessible_label().unwrap_or_default().to_string()))
            .collect();
        boxes.sort_by(|one, other| one.0.total_cmp(&other.0));
        let schedule = boxes.iter().position(|(_, label)| label == "Run on a schedule").unwrap();
        assert_eq!(schedule, checks - 2, "{kind}: {boxes:?}");
        let fields: Vec<f32> = inside(edge, "TextField").iter().map(|one| one.absolute_position().y).collect();
        let name = fields.iter().copied().fold(f32::INFINITY, f32::min);
        assert!(boxes[..schedule].iter().all(|(top, _)| *top < name), "{kind}: {boxes:?} / {name}");
        assert!(boxes[schedule].0 > name, "{kind}: {boxes:?} / {name}");
        assert!(fields.iter().chain(boxes.iter().map(|(top, _)| top)).all(|top| *top < add.y), "{kind}");
    }
}

#[test]
fn a_refresh_leaves_what_is_being_typed_alone() {
    let window = window();
    let root = tempfile::tempdir().unwrap();
    let mut plugin = Commands::new(Context::at(root.path()));
    let inspector = window.global::<Inspector<'_>>();
    ask(&mut plugin, root.path(), "new");
    let first = ask(&mut plugin, root.path(), "form:schedule");
    rows::fields(&inspector, first.fields.clone(), first.below.clone(), true);
    let columns = inspector.get_external_fields().iter().find(|one| one.id == "cron").unwrap().columns;
    let mut typed = columns.row_data(0).unwrap();
    typed.text = "15".into();
    columns.set_row_data(0, typed);
    rows::fields(&inspector, first.fields, first.below, false);
    let after = inspector.get_external_fields().iter().find(|one| one.id == "cron").unwrap().columns;
    assert_eq!(after.row_data(0).unwrap().text, "15");
    // 取消勾選：排程的欄位都不見
    let closed = ask(&mut plugin, root.path(), "form:schedule");
    rows::fields(&inspector, closed.fields, closed.below, false);
    assert!(inspector.get_external_fields().iter().all(|one| one.id != "cron" && one.id != "form:catch-up"));
}

#[test]
fn only_rows_that_can_be_ticked_have_a_checkbox() {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    let row = |checked| am_plugin::TabRow { text: "one".to_owned(), checked, ..am_plugin::TabRow::default() };
    let mut response = am_plugin::Response {
        rows: vec![row(None), row(Some(false)), row(Some(true))],
        ..am_plugin::Response::default()
    };
    rows::fill(&inspector, &mut response);
    let shown: Vec<i32> = inspector.get_external_rows().iter().map(|one| one.check).collect();
    assert_eq!(shown, [-1, 0, 1]);
}

#[test]
fn typing_in_a_cron_column_survives_the_answer_that_follows() {
    let window = window();
    let root = tempfile::tempdir().unwrap();
    let mut plugin = Commands::new(Context::at(root.path()));
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(304.0);
    inspector.set_root("/".into());
    inspector.set_external_tab("quick".into());
    ask(&mut plugin, root.path(), "new");
    let mut shown = ask(&mut plugin, root.path(), "form:schedule");
    rows::fill(&inspector, &mut shown);
    rows::fields(&inspector, shown.fields, shown.below, true);
    let sent = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&sent);
    inspector.on_external_field(move |id, text, _| record.borrow_mut().push((id.to_string(), text.to_string())));

    let field = ElementHandle::find_by_accessible_label(&window, "Hour").next().unwrap();
    let (at, size) = (field.absolute_position(), field.size());
    let position = LogicalPosition::new(at.x + size.width - 4.0, at.y + size.height / 2.0);
    // 點右邊的留白：游標放在最後
    let button = PointerEventButton::Left;
    window.window().dispatch_event(WindowEvent::PointerPressed { position, button });
    window.window().dispatch_event(WindowEvent::PointerReleased { position, button });
    let press = |key: &str| window.window().dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    press(",");
    // 外掛回答：預告的文字變了（這時還沒打完，所以是錯誤）；接著打的字要落在同一欄
    let query = Query {
        directory: Some(root.path().to_path_buf()),
        action: Some("set:hour".to_owned()),
        input: Some("9,".to_owned()),
        ..Query::default()
    };
    let answer = plugin.call(Method::Tab, &query).unwrap();
    rows::fields(&inspector, answer.fields, answer.below, false);
    press("8");
    let typed = |text: &str| ("hour".to_owned(), text.to_owned());
    assert_eq!(*sent.borrow(), [typed("9,"), typed("9,8")]);
}

#[test]
fn the_buttons_of_a_running_command_stay_inside_the_narrowest_pane() {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(304.0);
    inspector.set_root("/".into());
    inspector.set_external_tab("quick".into());
    let button = |id: &str| am_plugin::Action {
        id: id.to_owned(),
        title: id.to_owned(),
        icon: id.to_owned(),
        ..Default::default()
    };
    let row = am_plugin::TabRow {
        id: "a".to_owned(),
        text: "Update every dependency of the workspace".to_owned(),
        detail: "Failed (exit code 127)".to_owned(),
        icon: "spinner".to_owned(),
        expanded: Some(false),
        buttons: ["stop", "play", "copy", "close"].map(button).into(),
        ..am_plugin::TabRow::default()
    };
    rows::fill(&inspector, &mut am_plugin::Response { rows: vec![row], ..am_plugin::Response::default() });
    let pane = ElementHandle::find_by_element_type_name(&window, "ExternalPane").next().unwrap();
    let edge = pane.absolute_position().x + pane.size().width;
    let last = ElementHandle::find_by_accessible_label(&window, "close").next().unwrap();
    let end = last.absolute_position().x + last.size().width;
    assert!(end <= edge, "{end}/{edge}");
    let name =
        ElementHandle::find_by_accessible_label(&window, "Update every dependency of the workspace").next().unwrap();
    assert!(name.size().width >= 40.0, "{:?}", name.size());
}
