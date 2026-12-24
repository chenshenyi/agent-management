//! 核可的卡片與篩選：最窄的側欄也放得下，而且依內容長高、不互相疊到。

use std::fs;

use am_plugin::{Method, Plugin as _, Query};
use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle as _;

use crate::actions::{Context, approval};
use crate::gui::addons::rows;
use crate::gui::addons::tabs::approval::Approvals;
use crate::gui::layout_tests::{HIT, window};
use crate::gui::ui::Inspector;
use crate::model::approval::Content;

#[test]
fn approval_cards_and_filters_fit_the_narrowest_pane() {
    let window = window();
    let root = tempfile::tempdir().unwrap();
    let context = Context::at(root.path());
    let inside = root.path().join("inside");
    fs::create_dir_all(&inside).unwrap();
    for (title, body) in [("一個很長的標題".repeat(8), "一行內容 ".repeat(30)), ("短".to_owned(), "x\n".repeat(20))]
    {
        let wording = Content { title, body, ..Content::default() };
        approval::add(&context, &inside, "acceptance:web", wording, None).unwrap();
    }
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(304.0);
    inspector.set_root("/".into());
    inspector.set_external_tab("approval".into());
    let mut plugin = Approvals::new(context);
    let mut ask = |action: Option<&str>| {
        let query =
            Query { directory: Some(root.path().to_path_buf()), action: action.map(str::to_owned), ..Query::default() };
        plugin.call(Method::Tab, &query).unwrap()
    };
    rows::fill(&inspector, &mut ask(None));
    let pane = ElementHandle::find_by_element_type_name(&window, "ExternalPane").next().unwrap();
    let edge = pane.absolute_position().x + pane.size().width;
    let cards: Vec<_> = ElementHandle::find_by_element_type_name(&window, "EntryCard").collect();
    assert_eq!(cards.len(), 2);
    let mut below = 0.0;
    for card in &cards {
        let (top, height) = (card.absolute_position().y, card.size().height);
        assert!(top >= below, "a card starts at {top}, above the end of the one before it ({below})");
        below = top + height;
        let buttons = card.query_descendants().match_inherits("ActionButton").find_all();
        assert_eq!(buttons.len(), 3);
        for button in buttons {
            let end = button.absolute_position().x + button.size().width;
            let bottom = button.absolute_position().y + button.size().height;
            assert!(end <= edge && bottom <= below, "{:?} ends at {end}/{edge}", button.accessible_label());
        }
    }
    for service in ["github", "gitlab", "jira", "proposal", "acceptance"] {
        rows::fill(&inspector, &mut ask(Some(&format!("service:{service}"))));
    }
    for group in ["github/pr", "github/issue", "gitlab/mr", "gitlab/issue"] {
        rows::fill(&inspector, &mut ask(Some(&format!("group:{group}"))));
    }
    for tag in ElementHandle::find_by_element_type_name(&window, "ToggleChip") {
        let end = tag.absolute_position().x + tag.size().width;
        assert!(end <= edge + 0.5 && tag.size().width >= HIT, "{:?} ends at {end}/{edge}", tag.accessible_label());
    }
}
