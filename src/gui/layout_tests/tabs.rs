//! 右側欄的分頁列：露在外面的都看得到，收起來的在「⋯」裡，放不下時「⋯」與收合按鈕照樣點得到。

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::platform::{PointerEventButton, WindowEvent, update_timers_and_animations};
use slint::{ComponentHandle as _, LogicalPosition, LogicalSize, Model as _, ModelRc, VecModel};

use super::{HIT, window};
use crate::gui::ui::{AppWindow, ExternalAction, Inspector, TabEntry};

pub(super) const FRONT: [(&str, &str); 6] = [
    ("files", "Files"),
    ("search", "Search"),
    ("git", "Git"),
    ("github", "GitHub"),
    ("todo", "To-do"),
    ("approval", "Approvals"),
];
const TUCKED: [(&str, &str); 5] = [
    ("quick", "Commands"),
    ("heavy", "Queue"),
    ("bookmarks", "Bookmarks"),
    ("memory", "Memory"),
    ("snapshots", "Changes"),
];

/// 照 `src/gui/addons/tab/bar.rs` 填分頁列
pub(super) fn fill(window: &AppWindow, front: &[(&str, &str)], tucked: &[(&str, &str)], current: &str) {
    let entries = |tabs: &[(&str, &str)], shown: bool| {
        tabs.iter()
            .map(|(id, name)| TabEntry { id: (*id).into(), title: (*name).into(), front: shown })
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
fn named(window: &AppWindow, width: f32) -> usize {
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
    // 放得下時全部有名稱；預設寬度與最窄時只有選到的有
    for (width, names) in [(640.0, 6), (360.0, 1), (304.0, 1)] {
        assert_eq!(named(&window, width), names, "{width}");
    }
    // 從「⋯」打開的多一個
    let visiting = [&FRONT[..], &[("bookmarks", "Bookmarks")]].concat();
    fill(&window, &visiting, &TUCKED, "bookmarks");
    // 最窄時名稱放不下，只剩圖示
    for (width, names) in [(360.0, 1), (304.0, 0)] {
        assert_eq!(named(&window, width), names, "{width}");
    }

    // 全部都露出來也不會把「⋯」擠掉（分頁本身左右捲）
    fill(&window, &[&FRONT[..], &TUCKED[..], &[("gitlab", "GitLab")]].concat(), &[], "git");
    named(&window, 450.0);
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
    page.set_external_toggles(ModelRc::from(Rc::clone(&rows)));
    let shown = Rc::clone(&rows);
    page.on_external_act(move |_, id| {
        for (at, one) in chips(usize::from(id == "#42")).into_iter().enumerate() {
            shown.set_row_data(at, one);
        }
    });
    let find = |label: &str| {
        let mut all = ElementHandle::find_by_element_type_name(&window, "ToggleChip");
        all.find(|one| one.accessible_label().as_deref() == Some(label)).unwrap()
    };
    for (label, other) in [("Session", "#42"), ("#42", "Session"), ("Session", "#42")] {
        let chip = find(label);
        let (at, size) = (chip.absolute_position(), chip.size());
        let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        for event in [
            WindowEvent::PointerPressed { position, button: PointerEventButton::Left },
            WindowEvent::PointerReleased { position, button: PointerEventButton::Left },
        ] {
            window.window().dispatch_event(event);
        }
        assert_eq!(
            (find(label).accessible_checked(), find(other).accessible_checked()),
            (Some(true), Some(false)),
            "{label}"
        );
    }
}
