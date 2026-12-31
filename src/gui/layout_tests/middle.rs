//! 中間欄：標題列寫現在看的是什麼、按鈕放不下時不切半，提示寫在標題列，
//! 檢視工具列的位置不跟著模式移動，每一段改動的暫存鈕，新 session 的起手式。

use std::cell::RefCell;
use std::fs;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::WindowEvent;
use slint::{ComponentHandle as _, LogicalSize, ModelRc, VecModel};

use super::super::flow_tests::{Stage, git};
use super::super::inspector;
use super::find::{center, click, labelled};
use super::{HIT, window};
use crate::gui::ui::{
    AppWindow, Conversation, Detail, Features, Hunks, Inspector, Place, Terminal, TitleHint, TurnEntry, ViewRow, Web,
};

fn settle() {
    mock_elapsed_time(Duration::from_millis(50));
}

/// 中間欄寬 420：兩邊側欄佔掉其餘的
fn narrow(window: &AppWindow) -> (f32, f32) {
    let inspector = window.global::<Inspector<'_>>();
    window.window().set_size(LogicalSize::new(1100.0, 700.0));
    inspector.set_left_open(true);
    inspector.set_left_width(260.0);
    inspector.set_right_open(true);
    inspector.set_right_width(420.0);
    settle();
    (260.0, 680.0)
}

#[test]
fn title_bar_buttons_stay_whole_in_a_narrow_middle_column() {
    let window = window();
    let (left, right) = narrow(&window);
    let title = "一段很長很長、放不下的 session 標題 ".repeat(5);
    window.set_selected("session:a".into());
    window.set_place(Place { kind: "worktree".into(), name: "shop".into(), ..Place::default() });
    window.set_detail(Detail { id: "a".into(), title: title.as_str().into(), running: true, ..Detail::default() });
    settle();
    let shown: Vec<ElementHandle> = ["NavButton", "IconButton"]
        .into_iter()
        .flat_map(|name| ElementHandle::find_by_element_type_name(&window, name))
        .filter(|one| one.absolute_position().y < 40.0 && one.absolute_position().x >= left)
        .filter(|one| one.absolute_position().x < right)
        .collect();
    let labels: Vec<String> = shown.iter().filter_map(ElementHandle::accessible_label).map(Into::into).collect();
    for wanted in ["New session", "Stop", "More"] {
        assert!(labels.iter().any(|label| label == wanted), "{wanted}: {labels:?}");
    }
    for button in shown {
        let (x, width) = (button.absolute_position().x, button.size().width);
        assert!(width >= HIT && x + width <= right, "{:?}: {x}+{width}", button.accessible_label());
    }
    let written: Vec<ElementHandle> = ElementHandle::find_by_accessible_label(&window, &title).collect();
    let name = written.iter().find(|one| one.absolute_position().y < 40.0).unwrap();
    assert!(name.size().width >= 100.0, "{:?}", name.size());
}

/// session 的標題列只留自己的動作：不能開新網頁，也不寫它在哪個資料夾
#[test]
fn a_session_title_bar_keeps_to_the_session() {
    let window = window();
    window.global::<Features<'_>>().set_webview(true);
    let shown = |label: &str| {
        settle();
        ElementHandle::find_by_accessible_label(&window, label).any(|one| one.absolute_position().y < 40.0)
    };
    window.set_place(Place {
        kind: "worktree".into(),
        name: "shop".into(),
        branch: "login".into(),
        ..Place::default()
    });
    assert!(shown("New web page") && shown("login"));
    window.set_place(Place::default());
    window.set_selected("session:a".into());
    window.set_detail(Detail { id: "a".into(), title: "t".into(), place: "shop / login".into(), ..Detail::default() });
    assert!(shown("t") && shown("More"));
    assert!(!shown("New web page") && !shown("View in terminal") && !shown("shop / login"));
}

/// 第幾問是一顆按鈕，按了從清單挑；前面的還在讀時不能按
#[test]
fn the_question_number_opens_the_list_of_questions() {
    let window = window();
    window.set_selected("session:a".into());
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    let conversation = window.global::<Conversation<'_>>();
    let turn = |number: i32| TurnEntry { number, text: format!("ask {number}").into(), ..TurnEntry::default() };
    conversation.set_entries(ModelRc::new(VecModel::from(vec![turn(2), turn(1)])));
    conversation.set_current(1);
    settle();
    assert_eq!(labelled(&window, "ask 1").len(), 0);
    click(&window, center(&labelled(&window, "Question 2 of 2")[0]));
    settle();
    assert_eq!(labelled(&window, "ask 1").len(), 1);
    conversation.set_loading(true);
    settle();
    assert_eq!(labelled(&window, "Question 2 of 2").len(), 0);
}

#[test]
fn a_hint_above_a_native_view_is_written_in_the_title_bar() {
    let window = window();
    window.global::<Terminal<'_>>().set_current("a".into());
    window.global::<Terminal<'_>>().set_title("zsh".into());
    settle();
    let button = labelled(&window, "Close terminal").remove(0);
    window.window().dispatch_event(WindowEvent::PointerMoved { position: center(&button) });
    settle();
    assert_eq!(window.global::<TitleHint<'_>>().get_text(), "Close terminal");
    // 標題列寫的是字，按鈕本身是另一個
    let written: Vec<ElementHandle> = ElementHandle::find_by_accessible_label(&window, "Close terminal").collect();
    assert!(written.iter().any(|one| one.absolute_position().y < 40.0), "not in the title bar");
    let top = window.global::<Terminal<'_>>().get_top();
    assert!(written.iter().all(|one| one.absolute_position().y < top));
    window.global::<Web<'_>>().set_current("".into());
}

#[test]
fn the_end_of_the_viewer_header_does_not_move_between_modes() {
    let window = window();
    window.set_page(2);
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_view_title("notes.md".into());
    let place = |label: &str| {
        settle();
        labelled(&window, label).iter().map(center).find(|at| at.y < 200.0 && at.y > 40.0)
    };
    let close = place("Close").unwrap();
    inspector.set_view_preview(true);
    inspector.set_view_diff(true);
    inspector.set_view_files(3);
    assert_eq!(place("Close"), Some(close));
}

#[test]
fn each_hunk_of_a_diff_has_its_own_button() {
    let window = window();
    window.set_page(2);
    let row = |number: &str| ViewRow { kind: 3, text: "@@ -1 +1 @@".into(), path: number.into(), ..ViewRow::default() };
    window.global::<Inspector<'_>>().set_view_lines(ModelRc::new(VecModel::from(vec![row("1"), row("2")])));
    let hunks = window.global::<Hunks<'_>>();
    let asked = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&asked);
    hunks.on_apply(move |number| record.borrow_mut().push(number.to_string()));
    settle();
    assert_eq!(labelled(&window, "Stage this hunk").len(), 0, "only a diff of the working folder has them");
    hunks.set_on(true);
    settle();
    let buttons = labelled(&window, "Stage this hunk");
    assert_eq!(buttons.len(), 2);
    buttons[1].invoke_accessible_default_action();
    assert_eq!(*asked.borrow(), ["2"]);
    hunks.set_staged(true);
    settle();
    assert_eq!(labelled(&window, "Unstage this hunk").len(), 2);
}

#[test]
fn only_a_session_without_a_conversation_offers_ways_to_start() {
    let window = window();
    window.set_selected("session:a".into());
    window.set_detail(Detail { id: "a".into(), idle: true, ..Detail::default() });
    let offered = || {
        settle();
        labelled(&window, "Set a goal").len()
    };
    assert_eq!(offered(), 1);
    window.global::<Conversation<'_>>().set_loading(true);
    assert_eq!(offered(), 0);
    window.global::<Conversation<'_>>().set_loading(false);
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    assert_eq!(offered(), 0);
}

/// 按畫面上的按鈕：暫存那一段、重讀，再到已暫存的那一份取消
#[test]
fn the_hunk_buttons_stage_and_unstage_that_hunk() {
    let stage = Stage::new();
    let folder = stage.repository("shop");
    let mut lines: Vec<String> = (1..=30).map(|number| format!("line {number}\n")).collect();
    let file = folder.join("a.txt");
    fs::write(&file, lines.concat()).unwrap();
    git(&folder, &["add", "."]);
    git(&folder, &["commit", "-qm", "lines"]);
    "top\n".clone_into(&mut lines[1]);
    "bottom\n".clone_into(&mut lines[27]);
    fs::write(&file, lines.concat()).unwrap();
    stage.open(&folder, "files");
    let staged = || {
        let done = Command::new("git").args(["diff", "--cached"]).current_dir(&folder).output().unwrap();
        String::from_utf8(done.stdout).unwrap()
    };
    let shows = |shown: &Stage, text: &str| shown.lines().iter().any(|one| one == text);

    inspector::show_diff(&stage.gui, "a.txt".to_owned(), false);
    stage.wait("the diff", |stage| shows(stage, "bottom"));
    settle();
    let buttons = labelled(&stage.window, "Stage this hunk");
    assert_eq!(buttons.len(), 2);
    click(&stage.window, center(&buttons[1]));
    stage.wait("the hunk to leave", |stage| !shows(stage, "bottom") && shows(stage, "top"));
    assert!(staged().contains("+bottom") && !staged().contains("+top"), "{}", staged());

    inspector::show_diff(&stage.gui, "a.txt".to_owned(), true);
    stage.wait("the staged diff", |stage| shows(stage, "bottom"));
    settle();
    let undo = labelled(&stage.window, "Unstage this hunk");
    assert_eq!(undo.len(), 1);
    click(&stage.window, center(&undo[0]));
    stage.wait("nothing staged", |_| staged().is_empty());
}
