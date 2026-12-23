//! 右側欄的分頁列：內建分頁全開時，預設寬度與最窄都看得到每一個。

use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, LogicalSize};

use super::{HIT, window};
use crate::gui::ui::{AppWindow, Features, Inspector};

/// 每個分頁都在收合按鈕左邊、點得到；回傳有幾個帶名稱
fn named(window: &AppWindow, width: f32, tabs: usize) -> usize {
    window.global::<Inspector<'_>>().set_right_width(width);
    let toggle = ElementHandle::find_by_accessible_label(window, "Collapse right sidebar").last().unwrap();
    let edge = toggle.absolute_position().x;
    let right = window.window().size().to_logical(window.window().scale_factor()).width;
    assert!(edge + toggle.size().width <= right, "the collapse button leaves the window in a pane of {width}");
    let found: Vec<_> = ElementHandle::find_by_element_type_name(window, "TabButton").collect();
    assert_eq!(found.len(), tabs, "{width}");
    for tab in &found {
        let end = tab.absolute_position().x + tab.size().width;
        let label = tab.accessible_label();
        assert!(end <= edge && tab.size().width >= HIT, "{label:?} ends at {end}/{edge} in a pane of {width}");
    }
    found.iter().filter(|tab| !tab.query_descendants().match_inherits("Text").find_all().is_empty()).count()
}

#[test]
fn every_built_in_tab_is_visible_without_scrolling() {
    let window = window();
    window.window().set_size(LogicalSize::new(1800.0, 800.0));
    let features = window.global::<Features<'_>>();
    features.set_files(true);
    features.set_search(true);
    features.set_git(true);
    features.set_todo(true);
    features.set_quick(true);
    features.set_pueue(true);
    features.set_bookmarks(true);
    features.set_memory(true);
    features.set_github(true);
    features.set_gitlab(true);
    features.set_snapshots(true);
    features.set_approval(false);
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_external_tab("git".into());
    // 不是 git repo：跟 git 有關的都不在；是 repo 但 remote 不在 GitHub、GitLab：只多 Git 與改動
    inspector.set_session(true);
    assert_eq!(named(&window, 1000.0, 7), 7);
    inspector.set_repository(true);
    assert_eq!(named(&window, 1000.0, 9), 9);
    inspector.set_on_github(true);
    assert_eq!(named(&window, 1100.0, 10), 10);
    inspector.set_on_gitlab(true);
    features.set_approval(true);
    inspector.set_approvals(3);
    // 沒選到的只留圖示；選到的名稱放得下才顯示，不能把別的擠出去（位置在 `named` 裡檢查）
    // 最窄時放得下 11 個；同時有 GitHub 與 GitLab remote 的 repo 才會有 12 個，那時左右捲
    for (width, chosen, tabs, names) in [(450.0, "git", 12, 1), (304.0, "approval", 11, 0)] {
        inspector.set_on_gitlab(tabs == 12);
        inspector.set_external_tab(chosen.into());
        assert_eq!(named(&window, width, tabs), names, "{chosen} in a pane of {width}");
    }
    assert_eq!(ElementHandle::find_by_accessible_label(&window, "Approvals (3 waiting for you)").count(), 1);
    let dots = |tab: &ElementHandle| tab.query_descendants().match_inherits("Dot").find_all().len();
    let marked = ElementHandle::find_by_element_type_name(&window, "TabButton").filter(|tab| dots(tab) == 1).count();
    assert_eq!(marked, 1, "only the tab with something waiting has a dot");
}
