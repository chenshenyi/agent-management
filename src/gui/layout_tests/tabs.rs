//! 右側欄的分頁列：內建分頁全開時，預設寬度與最窄都看得到每一個。

use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle as _;

use super::{HIT, window};
use crate::gui::ui::{Features, Inspector};

#[test]
fn every_built_in_tab_is_visible_without_scrolling() {
    let window = window();
    let features = window.global::<Features<'_>>();
    features.set_files(true);
    features.set_search(true);
    features.set_git(true);
    features.set_github(true);
    features.set_gitlab(true);
    features.set_todo(true);
    features.set_quick(true);
    features.set_snapshots(true);
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_session(true);
    inspector.set_external_tab("quick".into());
    for (width, named) in [(900.0, 8), (360.0, 1), (260.0, 0)] {
        inspector.set_right_width(width);
        let toggle = ElementHandle::find_by_accessible_label(&window, "收合右側欄").last().unwrap();
        let edge = toggle.absolute_position().x;
        let tabs: Vec<_> = ElementHandle::find_by_element_type_name(&window, "TabButton").collect();
        assert_eq!(tabs.len(), 8, "{width}");
        for tab in &tabs {
            let end = tab.absolute_position().x + tab.size().width;
            let label = tab.accessible_label();
            assert!(end <= edge && tab.size().width >= HIT, "{label:?} ends at {end}/{edge} in a pane of {width}");
        }
        let texts = tabs.iter().filter(|tab| !tab.query_descendants().match_inherits("Text").find_all().is_empty());
        assert_eq!(texts.count(), named, "tabs with a name in a pane of {width}");
    }
}
