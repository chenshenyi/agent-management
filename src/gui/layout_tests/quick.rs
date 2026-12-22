//! 快速指令的表單：選項最多的時候，最窄的側欄也放得下。

use std::path::Path;

use am_plugin::{Method, Plugin as _, Query};
use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, Model as _};

use super::{HIT, window};
use crate::actions::Context;
use crate::gui::addons::rows;
use crate::gui::addons::tabs::quick::Commands;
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
    inspector.set_right_width(260.0);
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
    for (kind, checks, inputs) in [("terminal", 3, 6), ("background", 4, 8), ("prompt", 3, 6)] {
        let mut response = ask(&mut plugin, root.path(), &format!("form:kind:{kind}"));
        rows::fill(&inspector, &mut response);
        rows::fields(&inspector, response.fields, response.below, true);
        let pane = ElementHandle::find_by_element_type_name(&window, "ExternalPane").next().unwrap();
        let edge = pane.absolute_position().x + pane.size().width;
        assert_eq!(inside(edge, "FilterTag").len(), 3, "{kind}");
        assert_eq!(inside(edge, "Check").len(), checks, "{kind}");
        assert_eq!(inside(edge, "TextField").len(), inputs, "{kind}");
        // 新增與取消同一行，排程在它們下面
        let buttons = inside(edge, "ActionButton");
        let place = |label: &str| {
            let found = buttons.iter().find(|one| one.accessible_label().is_some_and(|text| text == label));
            found.unwrap().absolute_position()
        };
        let (add, cancel) = (place("Add"), place("Cancel"));
        assert!((add.y - cancel.y).abs() < 0.5 && add.x < cancel.x, "{kind}");
        let schedule = inside(edge, "Check")
            .into_iter()
            .find(|one| one.accessible_label().is_some_and(|text| text == "Run on a schedule"));
        assert!(schedule.unwrap().absolute_position().y > add.y, "{kind}");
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
    let columns = inspector.get_external_below().iter().find(|one| one.id == "cron").unwrap().columns;
    let mut typed = columns.row_data(0).unwrap();
    typed.text = "15".into();
    columns.set_row_data(0, typed);
    rows::fields(&inspector, first.fields, first.below, false);
    let after = inspector.get_external_below().iter().find(|one| one.id == "cron").unwrap().columns;
    assert_eq!(after.row_data(0).unwrap().text, "15");
    // 取消勾選：排程的欄位都不見
    let closed = ask(&mut plugin, root.path(), "form:schedule");
    rows::fields(&inspector, closed.fields, closed.below, false);
    assert_eq!(inspector.get_external_below().row_count(), 1);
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
