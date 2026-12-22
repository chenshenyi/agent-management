//! 快速指令的表單：選項最多的時候，最窄的側欄也放得下。

use std::path::Path;

use am_plugin::{Method, Plugin as _, Query};
use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle as _;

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
    ask(&mut plugin, root.path(), "form:when:weekly");
    for kind in ["terminal", "background", "prompt"] {
        let mut response = ask(&mut plugin, root.path(), &format!("form:kind:{kind}"));
        let expected = response.filters.len();
        rows::fill(&inspector, &mut response);
        rows::fields(&inspector, response.fields, true);
        let pane = ElementHandle::find_by_element_type_name(&window, "ExternalPane").next().unwrap();
        let edge = pane.absolute_position().x + pane.size().width;
        let tags: Vec<_> = ElementHandle::find_by_element_type_name(&window, "FilterTag").collect();
        assert_eq!(tags.len(), expected, "{kind}");
        for tag in &tags {
            let end = tag.absolute_position().x + tag.size().width;
            assert!(end <= edge + 0.5 && tag.size().width >= HIT, "{:?} ends at {end}/{edge}", tag.accessible_label());
        }
        let inputs = ElementHandle::find_by_element_type_name(&window, "TextField")
            .filter(|one| one.absolute_position().x >= pane.absolute_position().x)
            .count();
        assert!(inputs >= if kind == "background" { 4 } else { 2 }, "{kind}: {inputs}");
    }
}
