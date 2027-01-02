//! 畫面版面的檢查：用 Slint 的測試後端建出真正的視窗，量元件的位置與大小，擋設計規則被破壞。
//! 規則：選到的底色不貼著容器邊緣（上下至少 `INSET`）；按鈕類的點擊範圍至少 `HIT` 見方。
//! 元件靠除錯資訊找到（`ui/build.rs` 帶的）。

mod branch;
mod comments;
mod compare;
mod conversation;
pub(super) mod find;
mod locale;
mod menus;
mod middle;
mod pane;
mod picture;
mod popup;
mod scan;
mod settings;
mod web;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use i_slint_backend_testing::{ElementHandle, init_no_event_loop};
use pane::{change, tabs};
use slint::platform::update_timers_and_animations;
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::chrome::said::flatten;
use super::menus::install;
use super::ui::{
    AppWindow, Attach, Conversation, Detail, ExternalAction, ExternalField, Features, FilterGroup, FilterOption,
    Inspector, Pick, QueuedMessage, QuoteTag, RefEntry, TurnEntry,
};

/// 底色離容器上下邊緣至少多少（邏輯像素）
const INSET: f32 = 3.0;
/// 點擊範圍的最小邊長（跟 `Theme.control-compact` 一樣）
const HIT: f32 = 24.0;
/// 按鈕類的元件型別
const BUTTONS: [&str; 5] = ["TabButton", "IconButton", "ActionButton", "NavButton", "ToggleChip"];

fn window() -> AppWindow {
    init_no_event_loop();
    let window = AppWindow::new().unwrap();
    install(&window);
    flatten(&window);
    window.show().unwrap();
    window
}

#[test]
fn a_highlighted_tab_never_touches_the_edge_of_its_row() {
    let window = window();
    tabs::fill(&window, &tabs::FRONT, &[], "git");
    let tabs: Vec<_> = ElementHandle::find_by_element_type_name(&window, "TabButton").collect();
    assert!(!tabs.is_empty(), "no tab was found: the debug info may be missing");
    for tab in &tabs {
        let label = tab.accessible_label();
        let (row, top) = (tab.size().height, tab.absolute_position().y);
        let pills = tab.query_descendants().match_id("TabButton::pill").find_all();
        assert_eq!(pills.len(), 1, "{label:?} has no highlight element to measure");
        for pill in pills {
            let (y, height) = (pill.absolute_position().y - top, pill.size().height);
            assert!(y >= INSET && y + height <= row - INSET, "{label:?}: highlight {y}+{height} in a row of {row}");
        }
    }
}

#[test]
fn every_button_is_big_enough_to_hit() {
    let window = window();
    let mut measured = 0;
    for name in BUTTONS {
        for button in ElementHandle::find_by_element_type_name(&window, name) {
            measured += 1;
            let (size, label) = (button.size(), button.accessible_label());
            if size.width == 0.0 || size.height == 0.0 {
                continue;
            }
            assert!(size.width >= HIT && size.height >= HIT, "{name} {label:?} is {}x{}", size.width, size.height);
        }
    }
    assert!(measured > 5, "only {measured} buttons found");
}

#[test]
fn the_pick_card_holds_its_buttons_even_with_long_lines() {
    let window = window();
    let pick = window.global::<Pick<'_>>();
    pick.set_active(true);
    pick.set_marked(true);
    pick.set_target("很長的元件描述 ".repeat(40).into());
    pick.set_result("已複製到剪貼簿, 也放進輸入框".into());
    let cards: Vec<_> = ElementHandle::find_by_element_id(&window, "PickOverlay::card").collect();
    assert_eq!(cards.len(), 1);
    for card in cards {
        let bottom = card.absolute_position().y + card.size().height;
        let buttons: Vec<_> = card.query_descendants().match_inherits("ActionButton").find_all();
        assert_eq!(buttons.len(), 2);
        for button in buttons {
            let end = button.absolute_position().y + button.size().height;
            assert!(end <= bottom, "button ends at {end}, card at {bottom}");
        }
    }
}

#[test]
fn a_toggle_chip_is_only_as_wide_as_its_text() {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    let toggle = |title: &str| ExternalAction { id: title.into(), title: title.into(), ..ExternalAction::default() };
    inspector.set_right_open(true);
    inspector.set_right_width(480.0);
    inspector.set_root("/".into());
    inspector.set_external_tab("search".into());
    change(&window, |pane| pane.toggles = ModelRc::new(VecModel::from(vec![toggle("Match case"), toggle("Regex")])));
    let chips: Vec<_> = ElementHandle::find_by_element_type_name(&window, "ToggleChip").collect();
    assert_eq!(chips.len(), 2);
    for chip in chips {
        let texts = chip.query_descendants().match_inherits("Text").find_all();
        assert_eq!(texts.len(), 1);
        for text in texts {
            let spare = chip.size().width - text.size().width;
            assert!(spare <= 24.0, "{:?} is {spare} wider than its text", chip.accessible_label());
        }
    }
}

#[test]
fn a_quote_shows_as_a_removable_tag_above_the_input_tools() {
    let window = window();
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    let tag = QuoteTag { label: "a.rs:3".into(), text: "`src/a.rs:3`\n> x".into(), ..QuoteTag::default() };
    window.global::<Attach<'_>>().set_quotes(ModelRc::new(VecModel::from(vec![tag])));
    let removers: Vec<_> = ElementHandle::find_by_accessible_label(&window, "Remove a.rs:3").collect();
    assert_eq!(removers.len(), 1);
    for one in removers {
        assert!(one.size().height >= HIT && one.size().width >= HIT, "{:?}", one.size());
    }
}

#[test]
fn icon_buttons_sit_to_the_right_of_the_tab_input() {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(480.0);
    inspector.set_root("/".into());
    inspector.set_external_tab("files".into());
    let field =
        ExternalField { id: "filter".into(), placeholder: "Find files by name".into(), ..ExternalField::default() };
    change(&window, |pane| pane.fields = ModelRc::new(VecModel::from(vec![field])));
    let button = ExternalAction { id: "refresh".into(), title: "重讀分頁".into(), ..ExternalAction::default() };
    change(&window, |pane| pane.inline = ModelRc::new(VecModel::from(vec![button])));
    let inputs: Vec<_> = ElementHandle::find_by_accessible_label(&window, "重讀分頁").collect();
    let fields: Vec<_> = ElementHandle::find_by_element_type_name(&window, "TextField")
        .filter(|one| one.accessible_placeholder_text().is_some_and(|text| text == "Find files by name"))
        .collect();
    assert_eq!((inputs.len(), fields.len()), (1, 1));
    for (shown, beside) in inputs.iter().zip(&fields) {
        let (at, input) = (shown.absolute_position(), beside.absolute_position());
        assert!(
            at.x >= input.x + beside.size().width,
            "button at {}, input ends {}",
            at.x,
            input.x + beside.size().width
        );
        assert!(at.y >= input.y && at.y + shown.size().height <= input.y + beside.size().height);
    }
}

#[test]
fn the_pencil_on_a_queued_message_opens_an_editor() {
    let window = window();
    let queued = QueuedMessage { summary: "甲".into(), text: "甲\n乙".into(), ..QueuedMessage::default() };
    let detail = Detail { id: "a".into(), queued: ModelRc::new(VecModel::from(vec![queued])), ..Detail::default() };
    window.set_detail(detail);
    let save = || ElementHandle::find_by_element_type_name(&window, "QueueEditor").count();
    assert_eq!(save(), 0);
    let pencils: Vec<_> = ElementHandle::find_by_accessible_label(&window, "Edit this message").collect();
    assert_eq!(pencils.len(), 1);
    for pencil in pencils {
        pencil.invoke_accessible_default_action();
    }
    assert!(save() > 0);
    window.invoke_finish_editing();
    assert_eq!(save(), 0);
}

#[test]
fn the_caret_of_an_empty_text_area_sits_where_its_placeholder_starts() {
    let window = window();
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    let mut measured = 0;
    for area in ElementHandle::find_by_element_type_name(&window, "TextArea") {
        let texts = area.query_descendants().match_inherits("Text").find_all();
        let inputs = area.query_descendants().match_inherits("TextInput").find_all();
        for (text, input) in texts.first().into_iter().zip(inputs.first()) {
            measured += 1;
            let (placeholder, caret) = (text.absolute_position(), input.absolute_position());
            assert!(
                (placeholder.x - caret.x).abs() < 0.5 && (placeholder.y - caret.y).abs() < 0.5,
                "placeholder at {},{} but input at {},{}",
                placeholder.x,
                placeholder.y,
                caret.x,
                caret.y
            );
        }
    }
    assert!(measured > 0, "no text area was found");
}

#[test]
fn queued_messages_float_over_the_conversation_without_resizing_it() {
    let window = window();
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    let replies = || {
        let found: Vec<_> = ElementHandle::find_by_element_id(&window, "DetailPane::replies").collect();
        assert_eq!(found.len(), 1);
        found.first().map_or((0.0, 0.0), |one| (one.absolute_position().y, one.size().height))
    };
    let before = replies();
    let queued = QueuedMessage { summary: "甲".into(), text: "甲".into(), ..QueuedMessage::default() };
    let many = ModelRc::new(VecModel::from(vec![queued; 20]));
    window.set_detail(Detail { id: "a".into(), queued: many, ..Detail::default() });
    assert_eq!(replies(), before);
    let lists: Vec<_> = ElementHandle::find_by_element_type_name(&window, "QueuedList").collect();
    assert_eq!(lists.len(), 1);
    for list in lists {
        let (top, height) = (list.absolute_position().y, list.size().height);
        assert!(height < 200.0, "twenty messages make the list {height} tall");
        assert!(top >= before.0 && top + height <= before.0 + before.1 + 0.5, "{top}+{height} leaves {before:?}");
    }
}

#[test]
fn switches_sit_inside_the_field_and_its_buttons_after_it() {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(304.0);
    inspector.set_root("/".into());
    inspector.set_external_tab("search".into());
    let button = |title: &str| ExternalAction { id: title.into(), title: title.into(), ..ExternalAction::default() };
    let field = ExternalField {
        id: "query".into(),
        placeholder: "Search contents".into(),
        inner: ModelRc::new(VecModel::from(vec![button("Match case"), button("Regex")])),
        buttons: ModelRc::new(VecModel::from(vec![button("Search"), button("More")])),
        ..ExternalField::default()
    };
    change(&window, |pane| pane.fields = ModelRc::new(VecModel::from(vec![field])));
    // 照元件型別找：分頁鈕也叫「搜尋」
    let span = |kind: &str, label: &str| {
        let found: Vec<_> = ElementHandle::find_by_element_type_name(&window, kind)
            .filter(|one| one.accessible_label().is_some_and(|text| text == label))
            .collect();
        assert_eq!(found.len(), 1, "{label}");
        found.first().map_or((0.0, 0.0), |one| (one.absolute_position().x, one.size().width))
    };
    let inputs: Vec<_> = ElementHandle::find_by_element_type_name(&window, "TextField")
        .filter(|one| one.accessible_placeholder_text().is_some_and(|text| text == "Search contents"))
        .collect();
    assert_eq!(inputs.len(), 1);
    let (left, width) = inputs.first().map_or((0.0, 0.0), |one| (one.absolute_position().x, one.size().width));
    let (inner, search, advanced) =
        (span("IconButton", "Match case"), span("ActionButton", "Search"), span("ActionButton", "More"));
    assert!(inner.0 > left && inner.0 + inner.1 <= left + width, "switch {inner:?} outside input {left}+{width}");
    assert!(
        search.0 >= left + width && advanced.0 >= search.0 + search.1,
        "input {left}+{width}, {search:?} {advanced:?}"
    );
    // 打的字不會鑽到圖示底下：留白每個圖示 26px
    let regex = span("IconButton", "Regex");
    assert!(inner.0 >= left + width - 52.0 && regex.0 + regex.1 <= left + width, "{inner:?} {regex:?}");
    // 側欄最窄時整列仍放得下
    let panes: Vec<_> = ElementHandle::find_by_element_type_name(&window, "ExternalPane").collect();
    assert_eq!(panes.len(), 1);
    let edge = panes.first().map_or(0.0, |one| one.absolute_position().x + one.size().width);
    let end = advanced.0 + advanced.1;
    assert!(end <= edge + 0.5, "row ends at {end}, pane at {edge}");
}

#[test]
fn filter_tags_take_one_line_per_group_below_the_input() {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(304.0);
    inspector.set_root("/".into());
    inspector.set_external_tab("todo".into());
    change(&window, |pane| pane.placeholder = "New to-do (Enter)".into());
    let group = |labels: &[&str]| {
        let option = |label: &&str| FilterOption { key: (*label).into(), label: (*label).into(), ..Default::default() };
        let options = ModelRc::new(VecModel::from(labels.iter().map(option).collect::<Vec<_>>()));
        FilterGroup { options, ..FilterGroup::default() }
    };
    // 待辦的一行標籤帶一顆漏斗按鈕，另一行是一般分頁的第二組
    let mut first = group(&["Open", "Mine", "AI busy", "Done"]);
    first.menu = group(&["To-do"]).options;
    first.picked = 1;
    let groups = vec![first, group(&["Merged", "Closed"])];
    change(&window, |pane| pane.filters = ModelRc::new(VecModel::from(groups)));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&asked);
    inspector.on_external_act(move |_, _, action| seen.borrow_mut().push(action.to_string()));

    let input = ElementHandle::find_by_element_type_name(&window, "TextField")
        .find(|one| one.accessible_placeholder_text().is_some_and(|text| text == "New to-do (Enter)"))
        .map(|one| one.absolute_position().y + one.size().height)
        .unwrap();
    let edge = ElementHandle::find_by_element_type_name(&window, "ExternalPane")
        .map(|one| one.absolute_position().x + one.size().width)
        .next()
        .unwrap();
    let tags: Vec<_> = ElementHandle::find_by_element_type_name(&window, "ToggleChip").collect();
    assert_eq!(tags.len(), 6);
    let mut lines: Vec<f32> = tags.iter().map(|one| one.absolute_position().y).collect();
    lines.dedup();
    assert!(lines.len() == 2 && lines.iter().all(|line| *line >= input), "{lines:?} below {input}");
    for tag in &tags {
        let end = tag.absolute_position().x + tag.size().width;
        assert!(end <= edge + 0.5 && tag.size().width >= HIT, "{:?} ends at {end}/{edge}", tag.accessible_label());
        tag.invoke_accessible_default_action();
    }
    assert_eq!(asked.borrow().len(), 6);
    // 漏斗按鈕跟第一行標籤同一行，沒被擠出側欄
    let funnel = ElementHandle::find_by_accessible_label(&window, "More filters (1 selected)").next().unwrap();
    let (at, size) = (funnel.absolute_position(), funnel.size());
    assert!((at.y - tags[0].absolute_position().y).abs() < 1.0 && at.x + size.width <= edge + 0.5, "{at:?} {size:?}");
    // 選單裡勾一項送它的代號，清除送 `filter:clear`
    asked.borrow_mut().clear();
    funnel.invoke_accessible_default_action();
    for (kind, label) in [("Check", "To-do"), ("ActionButton", "Clear filters")] {
        let mut found = ElementHandle::find_by_element_type_name(&window, kind)
            .filter(|one| one.accessible_label().is_some_and(|text| text == label));
        found.next().unwrap().invoke_accessible_default_action();
    }
    assert_eq!(*asked.borrow(), ["To-do", "filter:clear"]);
}

#[test]
fn the_jump_to_the_latest_turn_stays_in_place_when_already_there() {
    let window = window();
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    let conversation = window.global::<Conversation<'_>>();
    conversation.set_entries(ModelRc::new(VecModel::from(vec![TurnEntry::default(); 3])));
    let jump = || {
        let found = ElementHandle::find_by_element_type_name(&window, "ActionButton")
            .find(|one| one.accessible_label().is_some_and(|label| label == "Latest"))
            .unwrap();
        (found.accessible_enabled(), found.absolute_position().x)
    };
    conversation.set_current(0);
    let (enabled, place) = jump();
    assert_eq!(enabled, Some(true));
    conversation.set_current(2);
    assert_eq!(jump(), (Some(false), place));
}

#[test]
fn what_is_attached_to_a_message_is_listed_under_it_and_opens() {
    let window = window();
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    let conversation = window.global::<Conversation<'_>>();
    let entry = |label: &str, opens| RefEntry {
        icon: "file".into(),
        label: label.into(),
        detail: "a/very/long/path/".repeat(20).into(),
        opens,
    };
    conversation.set_refs(ModelRc::new(VecModel::from(vec![entry("a.rs:3", true), entry("note", false)])));
    let opened = Rc::new(Cell::new(-1));
    let seen = Rc::clone(&opened);
    conversation.on_open_ref(move |index| seen.set(index));
    update_timers_and_animations();
    let card = ElementHandle::find_by_element_type_name(&window, "Question").next().unwrap();
    let rows: Vec<_> = ElementHandle::find_by_element_type_name(&window, "RefRow").collect();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert!(row.size().width <= card.size().width && row.size().height >= HIT, "{:?}", row.size());
    }
    rows[1].invoke_accessible_default_action();
    assert_eq!(opened.get(), -1, "沒有地方可以打開");
    rows[0].invoke_accessible_default_action();
    assert_eq!(opened.get(), 0);
}

#[test]
fn a_long_message_is_cut_until_expanded_and_folds_again_on_another_turn() {
    let window = window();
    window.global::<Features<'_>>().set_markdown(false);
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    let conversation = window.global::<Conversation<'_>>();
    let measure = || {
        let toggle = ElementHandle::find_by_element_type_name(&window, "ActionButton")
            .find(|one| one.accessible_label().is_some_and(|label| label == "Show all" || label == "Show less"));
        let card = ElementHandle::find_by_element_type_name(&window, "Question").next().unwrap();
        (card.size().height, toggle)
    };
    conversation.set_question("one line".into());
    assert!(measure().1.is_none());
    conversation.set_question("line\n".repeat(60).into());
    let (cut, toggle) = measure();
    toggle.unwrap().invoke_accessible_default_action();
    let (whole, _) = measure();
    assert!(cut < 280.0 && whole > 900.0, "{cut} {whole}");
    conversation.set_current(1);
    update_timers_and_animations();
    assert!((measure().0 - cut).abs() < 1.0);
}
