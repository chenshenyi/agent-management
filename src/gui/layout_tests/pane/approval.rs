//! 核可的卡片與篩選：最窄的側欄也放得下，而且依內容長高、不互相疊到。

use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::rc::Rc;

use am_plugin::{Method, Plugin as _, Query};
use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, LogicalSize};

use super::give;
use crate::actions::{Context, approval};
use crate::gui::addons::tabs::approval::Approvals;
use crate::gui::layout_tests::{HIT, window};
use crate::gui::ui::{AppWindow, Inspector};
use crate::model::approval::Content;
use crate::model::approval::part::Part;
use crate::model::approval::reply::Link;

/// 由上往下不重疊，裡面的東西不超出側欄
fn cards_fit(cards: &[ElementHandle], edge: f32) {
    let mut below = 0.0;
    for card in cards {
        let (top, height) = (card.absolute_position().y, card.size().height);
        assert!(top >= below, "a card starts at {top}, above the end of the one before it ({below})");
        below = top + height;
        let buttons = card.query_descendants().match_inherits("ActionButton").find_all();
        let mut last = top;
        for one in card.query_descendants().match_inherits("ChoiceButton").find_all() {
            let (start, size) = (one.absolute_position(), one.size());
            assert!(start.y >= last && start.x + size.width <= edge, "{:?} overlaps", one.accessible_label());
            // 折了幾行就長多高，標題與說明都在按鈕裡
            for text in one.query_descendants().match_inherits("Text").find_all() {
                let (at, inside) = (text.absolute_position(), text.size());
                assert!(at.x + inside.width <= start.x + size.width + 0.5, "{:?} is cut", one.accessible_label());
                assert!(at.y + inside.height <= start.y + size.height + 0.5, "{:?} is cut", one.accessible_label());
            }
            last = start.y + size.height;
        }
        let field = card.query_descendants().match_inherits("TextArea").find_all().remove(0);
        assert!(field.absolute_position().y >= last && field.size().height >= 50.0);
        for button in buttons {
            let end = button.absolute_position().x + button.size().width;
            let bottom = button.absolute_position().y + button.size().height;
            assert!(end <= edge && bottom <= below, "{:?} ends at {end}/{edge}", button.accessible_label());
        }
    }
}

/// 按下去（輔助使用的動作）送出那張卡片的那個選項
fn choices_are_pressed(window: &AppWindow) {
    let sent = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&sent);
    window.global::<Inspector<'_>>().on_external_act(move |_, _, action| seen.borrow_mut().push(action.to_string()));
    for one in ElementHandle::find_by_element_type_name(window, "ChoiceButton") {
        assert_eq!(one.accessible_checked(), Some(false));
        one.invoke_accessible_default_action();
    }
    assert_eq!(*sent.borrow(), ["pick:1", "pick:2", "new-session"]);
}

/// 各種長得沒地方放的卡片
fn add_cards(context: &Context, inside: &Path) {
    for (title, body) in [("一個很長的標題".repeat(8), "一行內容 ".repeat(30)), ("短".to_owned(), "x\n".repeat(20))]
    {
        let wording = Content { title, body, ..Content::default() };
        approval::add(context, inside, "acceptance:web", wording, None).unwrap();
    }
    let part = |title: &str| Part { title: title.repeat(9), body: "怎麼試 ".repeat(20), ..Part::default() };
    let parts = vec![part("子項目"), part("x")];
    let wording = Content { title: "分項".to_owned(), body: "x".to_owned(), parts, ..Content::default() };
    approval::add(context, inside, "acceptance:ios", wording, None).unwrap();
    let options = vec!["很長的選項".repeat(12), "x".repeat(90)];
    let details = [(1, "很長的說明".repeat(20))].into();
    let choices = Content { title: "選一個".to_owned(), options, details, ..Content::default() };
    approval::add(context, inside, "question", choices, None).unwrap();
    // 指令、按鈕上的字與標籤都長得沒有地方斷行
    let commanded = Content {
        title: "指令".to_owned(),
        body: "x".to_owned(),
        run: format!("make {}", "x".repeat(120)),
        run_name: "很長的按鈕字".repeat(5),
        tags: vec!["很長的標籤".repeat(6); 1],
        links: vec![Link::parse("看 MR=https://example.com/1")],
        ..Content::default()
    };
    approval::add(context, inside, "acceptance:web", commanded, None).unwrap();
}

#[test]
fn approval_cards_and_filters_fit_the_narrowest_pane() {
    let window = window();
    // 高到每張卡片都放得下，沒畫出來的量不到
    window.window().set_size(LogicalSize::new(1200.0, 3000.0));
    let root = tempfile::tempdir().unwrap();
    let context = Context::at(root.path());
    let inside = root.path().join("inside");
    fs::create_dir_all(&inside).unwrap();
    add_cards(&context, &inside);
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
    give(&window, &mut am_plugin::Response::default());
    let pane = ElementHandle::find_by_element_type_name(&window, "ExternalPane").next().unwrap();
    let edge = pane.absolute_position().x + pane.size().width;
    // 清單只畫看得到的，一次看一種
    for (service, count) in [("acceptance", 6), ("question", 1)] {
        give(&window, &mut ask(Some(&format!("service:{service}"))));
        let cards: Vec<_> = ElementHandle::find_by_element_type_name(&window, "EntryCard").collect();
        assert_eq!(cards.len(), count, "{service}");
        cards_fit(&cards, edge);
        if service == "question" {
            choices_are_pressed(&window);
        }
        ask(Some(&format!("service:{service}")));
    }
    for service in ["question", "github", "gitlab", "jira", "proposal", "acceptance"] {
        give(&window, &mut ask(Some(&format!("service:{service}"))));
    }
    for group in ["github/pr", "github/issue", "gitlab/mr", "gitlab/issue"] {
        give(&window, &mut ask(Some(&format!("group:{group}"))));
    }
    for tag in ElementHandle::find_by_element_type_name(&window, "ToggleChip") {
        let end = tag.absolute_position().x + tag.size().width;
        assert!(end <= edge + 0.5 && tag.size().width >= HIT, "{:?} ends at {end}/{edge}", tag.accessible_label());
    }
}
