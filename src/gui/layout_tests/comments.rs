//! 逐行意見：點行號會說是哪一列，卡片在那一行底下，清單不擠掉內容。

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, LogicalSize, ModelRc, VecModel};

use super::window;
use crate::gui::ui::{CommentRow, Comments, Features, Inspector, ViewRow};

#[test]
fn a_line_number_starts_a_comment_and_its_card_follows_the_line() {
    let window = window();
    window.set_page(2);
    let line = |number: &str| ViewRow { new: number.into(), text: "code".into(), ..ViewRow::default() };
    let card = ViewRow { kind: 6, edge: 3, path: "id".into(), text: "why\nthis".into(), ..ViewRow::default() };
    window.global::<Inspector<'_>>().set_view_lines(ModelRc::from([line("1"), card, line("2")]));
    let page = window.global::<Comments<'_>>();
    let picked = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&picked);
    page.on_pick(move |row, extend| seen.borrow_mut().push((row, extend)));
    let find = |label: &str| ElementHandle::find_by_accessible_label(&window, label).next();
    let second = find("Comment on line 2").unwrap();
    second.invoke_accessible_default_action();
    assert_eq!(*picked.borrow(), [(2, false)]);

    let first = find("Comment on line 1").unwrap();
    let shown = ElementHandle::find_by_element_type_name(&window, "CommentCard").next().unwrap();
    assert!(shown.absolute_position().y >= first.absolute_position().y + first.size().height);
    assert!(shown.absolute_position().y + shown.size().height <= second.absolute_position().y);

    // 沒有意見時不佔位置；很多則時清單有上限，內容還看得到
    assert!(find("Send to agent").is_none());
    let row = CommentRow { id: "id".into(), place: "a.rs:1".into(), body: "why".into(), ..CommentRow::default() };
    page.set_rows(ModelRc::new(VecModel::from(vec![row; 30])));
    page.set_writing(true);
    let send = find("Send to agent").unwrap();
    assert!(send.absolute_position().y + send.size().height < window.window().size().to_logical(1.0).height);
    assert!(find("Comment on line 1").is_some());

    // 用得到的動作都直接看得到，不收進「⋯」
    page.set_resolved(2);
    page.set_suggested(1);
    for label in ["Remove resolved", "Keep all suggestions", "Dismiss all"] {
        assert!(find(label).is_some(), "{label}");
    }
    // 中間區很窄時按鈕自己一列，不把面板撐高、也不跑出去
    let height = window.window().size().to_logical(1.0).height;
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_left_width(400.0);
    inspector.set_right_width(560.0);
    window.window().set_size(LogicalSize::new(1320.0, height));
    let clear = find("Remove resolved").unwrap();
    assert!(clear.absolute_position().y > height / 2.0, "{:?}", clear.absolute_position());
    assert!(find("Dismiss all").unwrap().absolute_position().y > clear.absolute_position().y);
    page.set_resolved(0);

    // 別人的 MR：只能送出 review；移除那個 extension 之後兩個都沒有
    page.set_reviewing(true);
    page.set_to_agent(false);
    let features = window.global::<Features<'_>>();
    features.set_approval(true);
    features.set_review(true);
    assert!(find("Submit review…").is_some() && find("Send to agent").is_none());
    assert!(find("Remove resolved").is_none());
    features.set_review(false);
    assert!(find("Submit review…").is_none());
}
