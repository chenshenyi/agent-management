//! 右鍵選單與「⋯」：列得出來、按得到，跟著 extension 出現。

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::find::{center, choose, choose_at, choose_from, labelled};
use super::window;
use crate::gui::ui::{AppWindow, Detail, Features, Inspector, Jump, Row};

/// 側欄的動作與它的對象
fn actions(window: &AppWindow) -> Rc<RefCell<Vec<String>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&seen);
    window.on_row_action(move |key, name| record.borrow_mut().push(format!("{name} {key}")));
    seen
}

#[test]
fn the_sidebar_menu_opens_each_kind_of_search() {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_left_open(true);
    inspector.set_left_width(200.0);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&opened);
    window.global::<Jump<'_>>().on_open(move |to| record.borrow_mut().push(to.to_string()));
    for item in ["Jump to…", "Files", "Search all conversations"] {
        choose(&window, "Jump and search", item);
    }
    assert_eq!(*opened.borrow(), ["places", "files", "chats"]);
    // 最窄的側欄也放得下，搜尋框還打得了字
    let button = &labelled(&window, "Jump and search")[0];
    assert!(button.absolute_position().x + button.size().width <= 200.0, "{:?}", button.absolute_position());
    let field = ElementHandle::find_by_element_type_name(&window, "TextField").next().unwrap();
    assert!(field.size().width >= 100.0, "{:?}", field.size());
    // 兩個都移除就沒有這顆按鈕
    let features = window.global::<Features<'_>>();
    features.set_jump(false);
    choose(&window, "Jump and search", "Search all conversations");
    features.set_chats(false);
    assert_eq!(labelled(&window, "Jump and search").len(), 0);
}

#[test]
fn a_session_can_be_muted_from_the_title_bar() {
    let window = window();
    let seen = actions(&window);
    window.set_selected("session:a".into());
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    // 右側欄的分頁也有一顆「⋯」，標題列的在它左邊
    window.global::<Inspector<'_>>().set_right_open(true);
    let choose = |item: &str| {
        let place = |one: &ElementHandle| one.absolute_position().x;
        let all = labelled(&window, "More").into_iter();
        choose_from(&window, &all.min_by(|one, other| place(one).total_cmp(&place(other))).unwrap(), item);
    };
    for item in ["Mute notifications", "Branch the conversation…", "Remove session record"] {
        choose(item);
    }
    window.set_detail(Detail { id: "a".into(), quiet: true, ..Detail::default() });
    choose("Mute notifications");
    // 「在終端機查看」也在這裡；開在終端機裡時不能再按
    let opened = Rc::new(RefCell::new(0));
    let count = Rc::clone(&opened);
    window.on_open(move || *count.borrow_mut() += 1);
    choose("View in terminal");
    window.set_detail(Detail { id: "a".into(), running: true, ..Detail::default() });
    choose("Stop and view in terminal");
    assert_eq!(*opened.borrow(), 2);
    let expected = ["mute", "branch", "remove-session", "unmute"].map(|name| format!("{name} session:a"));
    assert_eq!(*seen.borrow(), expected);
}

#[test]
fn a_repo_offers_to_clean_up_its_worktrees() {
    let window = window();
    window.global::<Inspector<'_>>().set_left_open(true);
    let seen = actions(&window);
    let row = Row { key: "dir:/shop".into(), label: "shop".into(), kind: "repository".into(), ..Row::default() };
    window.set_rows(ModelRc::new(VecModel::from(vec![row])));
    let card = ElementHandle::find_by_element_type_name(&window, "TreeRow").next().unwrap();
    choose_at(&window, center(&card), "Clean up worktrees…");
    assert_eq!(*seen.borrow(), ["clean-worktrees dir:/shop"]);
}
