//! 自己畫的右鍵選單：滑鼠、鍵盤、焦點、位置與子選單。

mod dialogs;
mod said;

use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle as _, LogicalPosition, ModelRc, SharedString, VecModel};

use super::find::{center, choose_at, click, items, labelled, pick, right_click};
use super::pane::change;
use super::window;
use crate::gui::ui::{AppWindow, Detail, ExternalAction, ExternalRow, Inspector, ModeOption, Row, Web};
use crate::gui::web::place;
use am_webview::Frame;

fn press(window: &AppWindow, key: impl Into<SharedString>) {
    let text = key.into();
    window.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.window().dispatch_event(WindowEvent::KeyReleased { text });
    mock_elapsed_time(Duration::from_millis(50));
}

fn entries(window: &AppWindow) -> Vec<ElementHandle> {
    let rows = ElementHandle::find_by_element_type_name(window, "MenuRow");
    rows.flat_map(|row| row.query_descendants().match_inherits("TouchArea").find_all()).collect()
}

fn titles(window: &AppWindow) -> Vec<String> {
    entries(window).iter().filter_map(|one| one.accessible_label().map(Into::into)).collect()
}

/// 亮著的那幾列
fn lit(window: &AppWindow) -> Vec<String> {
    let lit = entries(window).into_iter().filter(|one| one.accessible_item_selected() == Some(true));
    lit.filter_map(|one| one.accessible_label().map(Into::into)).collect()
}

/// 側欄一張 repo 卡片；回傳卡片中央與收到的動作
fn repository(window: &AppWindow) -> (LogicalPosition, Rc<RefCell<Vec<String>>>) {
    window.global::<Inspector<'_>>().set_left_open(true);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&seen);
    window.on_row_action(move |key, name| record.borrow_mut().push(format!("{name} {key}")));
    let row = Row { key: "dir:/shop".into(), label: "shop".into(), kind: "repository".into(), ..Row::default() };
    window.set_rows(ModelRc::new(VecModel::from(vec![row])));
    let card = ElementHandle::find_by_element_type_name(window, "TreeRow").next().unwrap();
    (center(&card), seen)
}

/// 打開著的選單卡片都在視窗裡
fn assert_inside(window: &AppWindow) {
    let whole = window.window().size().to_logical(window.window().scale_factor());
    let cards: Vec<_> = ElementHandle::find_by_element_type_name(window, "MenuList").collect();
    assert!(!cards.is_empty(), "no menu is open");
    for card in cards {
        let (at, size) = (card.absolute_position(), card.size());
        assert!(
            at.x >= 0.0 && at.y >= 0.0 && at.x + size.width <= whole.width && at.y + size.height <= whole.height,
            "{at:?} {size:?} in {whole:?}"
        );
    }
}

#[test]
fn a_repo_menu_lists_only_what_applies_with_the_common_things_first() {
    let window = window();
    let (card, seen) = repository(&window);
    right_click(&window, card);
    assert_eq!(
        titles(&window),
        [
            "New worktree…",
            "Open folder in ",
            "Copy path",
            "Note…",
            "Status…",
            "Clean up worktrees…",
            "Add to the conversation"
        ]
    );
    // 開在指標的位置
    let list = ElementHandle::find_by_element_type_name(&window, "MenuList").next().unwrap();
    assert!((list.absolute_position().x - card.x).abs() < 0.5 && (list.absolute_position().y - card.y).abs() < 0.5);
    pick(&window, "Copy path");
    assert_eq!(*seen.borrow(), ["copy-path dir:/shop"]);
    assert_eq!(titles(&window), Vec::<String>::new(), "the menu closes");
}

#[test]
fn clicking_outside_or_escape_closes_without_doing_anything() {
    let window = window();
    let (card, seen) = repository(&window);
    right_click(&window, card);
    click(&window, LogicalPosition::new(700.0, 20.0));
    assert_eq!(titles(&window), Vec::<String>::new());
    right_click(&window, card);
    press(&window, Key::Escape);
    assert_eq!(titles(&window), Vec::<String>::new());
    assert!(seen.borrow().is_empty());
}

#[test]
fn the_keyboard_and_the_pointer_share_one_highlight() {
    let window = window();
    let (card, seen) = repository(&window);
    right_click(&window, card);
    assert_eq!(lit(&window), Vec::<String>::new());
    for (key, expected) in [
        (Key::DownArrow, "New worktree…"),
        (Key::DownArrow, "Open folder in "),
        (Key::UpArrow, "New worktree…"),
        (Key::UpArrow, "Add to the conversation"),
    ] {
        press(&window, key);
        assert_eq!(lit(&window), [expected]);
    }
    // 滑過別的一列：亮的換成它
    let position = center(&items(&window, "Note…")[0]);
    window.window().dispatch_event(WindowEvent::PointerMoved { position });
    assert_eq!(lit(&window), ["Note…"]);
    // 打字母跳到開頭符合的
    for expected in ["Clean up worktrees…", "Copy path"] {
        press(&window, "c");
        assert_eq!(lit(&window), [expected]);
    }
    press(&window, Key::Return);
    assert_eq!(*seen.borrow(), ["copy-path dir:/shop"]);
    assert_eq!(titles(&window), Vec::<String>::new());
}

#[test]
fn a_menu_near_the_corner_turns_back_into_the_window() {
    let window = window();
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    let (card, _) = repository(&window);
    let whole = window.window().size().to_logical(window.window().scale_factor());
    let row = |at: usize| Row {
        key: format!("dir:/{at}").into(),
        label: "x".into(),
        kind: "repository".into(),
        ..Row::default()
    };
    window.set_rows(ModelRc::new(VecModel::from((0..40).map(row).collect::<Vec<_>>())));
    // 最下面看得到的那張卡片
    let bottom = ElementHandle::find_by_element_type_name(&window, "TreeRow")
        .map(|one| center(&one))
        .filter(|at| at.y < whole.height - 100.0)
        .last()
        .unwrap();
    assert!(bottom.y > card.y);
    right_click(&window, bottom);
    assert_inside(&window);
    let list = ElementHandle::find_by_element_type_name(&window, "MenuList").next().unwrap();
    assert!(list.absolute_position().y + list.size().height <= bottom.y + 0.5, "it opens upwards");
}

/// 視窗很矮時選單縮到放得下，鍵盤移到的那一項捲進來
#[test]
fn a_menu_taller_than_the_window_scrolls() {
    let window = window();
    window.window().set_size(slint::LogicalSize::new(1000.0, 140.0));
    let (card, seen) = repository(&window);
    right_click(&window, card);
    assert_inside(&window);
    press(&window, Key::UpArrow);
    let list = ElementHandle::find_by_element_type_name(&window, "MenuList").next().unwrap();
    let bottom = items(&window, "Add to the conversation")[0].clone();
    let end = bottom.absolute_position().y + bottom.size().height;
    assert!(end <= list.absolute_position().y + list.size().height + 0.5, "{end} is out of sight");
    press(&window, Key::Return);
    assert_eq!(*seen.borrow(), ["refer dir:/shop"]);
}

/// 清單在選單開著時換了內容：動作還是給打開時的那一列
#[test]
fn the_menu_keeps_the_row_it_was_opened_on() {
    let window = window();
    let (card, seen) = repository(&window);
    right_click(&window, card);
    let other = Row { key: "dir:/api".into(), label: "api".into(), kind: "repository".into(), ..Row::default() };
    window.set_rows(ModelRc::new(VecModel::from(vec![other])));
    pick(&window, "Note…");
    assert_eq!(*seen.borrow(), ["note dir:/shop"]);
}

#[test]
fn the_focus_and_the_selection_of_a_field_survive_the_menu() {
    let window = window();
    window.global::<Inspector<'_>>().set_left_open(true);
    let field = ElementHandle::find_by_element_type_name(&window, "TextField")
        .find(|one| one.accessible_placeholder_text().is_some_and(|text| text == "Search worktrees, sessions"))
        .map(|one| center(&one))
        .unwrap();
    click(&window, field);
    for key in ["a", "b", "c"] {
        press(&window, key);
    }
    right_click(&window, field);
    // 沒有反白：拷貝與剪下不列
    assert_eq!(titles(&window), ["Undo", "Redo", "Paste", "Select All"]);
    press(&window, Key::Escape);
    press(&window, "d");
    assert_eq!(window.get_filter(), "abcd", "typing goes back to the field");
    choose_at(&window, field, "Select All");
    // 再按右鍵反白還在
    right_click(&window, field);
    assert_eq!(titles(&window), ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"]);
    pick(&window, "Cut");
    assert_eq!(window.get_filter(), "");
    for (item, expected) in [("Paste", "abcd"), ("Undo", ""), ("Redo", "abcd")] {
        choose_at(&window, field, item);
        assert_eq!(window.get_filter(), expected, "{item}");
    }
}

/// 多行輸入框與檔案編輯器的游標區自己收滑鼠事件，右鍵一樣要開得了選單
#[test]
fn a_right_click_opens_the_menu_in_multiline_inputs() {
    let window = window();
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    let area = ElementHandle::find_by_element_type_name(&window, "TextArea").next().map(|one| center(&one)).unwrap();
    right_click(&window, area);
    assert_eq!(titles(&window), ["Undo", "Redo", "Paste"]);
}

#[test]
fn the_model_menu_has_one_level_of_submenus() {
    let window = window();
    let mode = ModeOption { id: "plan".into(), title: "Plan".into() };
    let modes = ModelRc::new(VecModel::from(vec![mode]));
    window.set_detail(Detail { id: "a".into(), model: "opus".into(), modes, ..Detail::default() });
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&chosen);
    window.on_choose(move |what, value| record.borrow_mut().push(format!("{what}={value}")));
    let open = || {
        let chip = ElementHandle::find_by_element_type_name(&window, "ModelChip").next().unwrap();
        chip.invoke_accessible_default_action();
        mock_elapsed_time(Duration::from_millis(50));
    };
    open();
    assert_eq!(titles(&window), ["Models", "Effort", "Permission mode", "Output style"]);
    // → 進子選單、← 出來
    press(&window, Key::DownArrow);
    press(&window, Key::RightArrow);
    assert_eq!(titles(&window).len(), 9, "four headings and five models");
    assert_eq!(lit(&window).len(), 1, "only the row in the submenu is highlighted: {:?}", lit(&window));
    let checked: Vec<_> = entries(&window)
        .iter()
        .filter(|one| one.accessible_checked() == Some(true))
        .filter_map(ElementHandle::accessible_label)
        .collect();
    assert_eq!(checked, ["opus"]);
    assert_inside(&window);
    press(&window, Key::LeftArrow);
    assert_eq!(titles(&window).len(), 4);
    press(&window, Key::DownArrow);
    press(&window, Key::RightArrow);
    press(&window, "h");
    press(&window, Key::Return);
    assert_eq!(*chosen.borrow(), ["effort=high"]);
    assert_eq!(titles(&window), Vec::<String>::new());
    // 滑鼠移到「權限模式」就打開，按裡面的
    open();
    let position = center(&items(&window, "Permission mode")[0]);
    window.window().dispatch_event(WindowEvent::PointerMoved { position });
    pick(&window, "Plan");
    assert_eq!(*chosen.borrow(), ["effort=high", "mode=plan"]);
}

#[test]
fn a_tab_from_an_extension_brings_its_icons_checks_and_disabled_items() {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(400.0);
    inspector.set_root("/".into());
    inspector.set_external_tab("todo".into());
    let action = |id: &str, heading: &str| ExternalAction {
        id: id.into(),
        title: id.into(),
        heading: heading.into(),
        ..ExternalAction::default()
    };
    let menu = vec![
        action("remove", ""),
        ExternalAction { icon: "copy".into(), ..action("open", "") },
        ExternalAction { checked: true, ..action("kind", "Type") },
        ExternalAction { disabled: true, ..action("later", "Type") },
    ];
    let row = ExternalRow {
        id: "1".into(),
        text: "item".into(),
        check: -1,
        expanded: -1,
        menu: ModelRc::new(VecModel::from(menu)),
        ..ExternalRow::default()
    };
    change(&window, |pane| pane.rows = ModelRc::new(VecModel::from(vec![row])));
    let done = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&done);
    inspector.on_external_act(move |_, id, name| record.borrow_mut().push(format!("{id} {name}")));
    let line = ElementHandle::find_by_accessible_label(&window, "item").next().map(|one| center(&one)).unwrap();
    right_click(&window, line);
    // 危險的排最後
    assert_eq!(titles(&window), ["open", "kind", "later", "remove"]);
    let state = |label: &str| {
        let one = items(&window, label)[0].clone();
        (one.accessible_checked(), one.accessible_enabled())
    };
    assert_eq!(state("kind"), (Some(true), Some(true)));
    assert_eq!(state("later").1, Some(false));
    // 停用的按了沒事
    click(&window, center(&items(&window, "later")[0]));
    assert_eq!(titles(&window).len(), 4);
    pick(&window, "kind");
    assert_eq!(*done.borrow(), ["1 kind"]);
}

/// 網頁蓋在所有東西上面：選單壓到它才讓開，關掉就回來
#[test]
fn a_web_page_steps_aside_only_while_a_menu_covers_it() {
    let window = window();
    let (card, _) = repository(&window);
    let page = window.global::<Web<'_>>();
    let under = Frame { x: card.x, y: card.y, width: 300.0, height: 300.0 };
    let away = Frame { x: 700.0, y: 400.0, width: 200.0, height: 200.0 };
    assert!(!page.get_opened());
    assert!(place::free(&window, under) && place::free(&window, away));
    right_click(&window, card);
    assert!(!place::free(&window, under), "the menu is over it");
    assert!(place::free(&window, away), "nothing is over it");
    press(&window, Key::Escape);
    assert!(place::free(&window, under));
}

/// 開著「⋯」時那一列不見了（清單重讀）：不能當掉
#[test]
fn a_row_that_goes_away_while_its_menu_is_open_is_harmless() {
    let window = window();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_right_open(true);
    inspector.set_right_width(400.0);
    inspector.set_root("/".into());
    inspector.set_external_tab("todo".into());
    let row = ExternalRow {
        id: "1".into(),
        text: "item".into(),
        card: true,
        expanded: -1,
        menu: ModelRc::new(VecModel::from(vec![ExternalAction {
            id: "go".into(),
            title: "go".into(),
            ..ExternalAction::default()
        }])),
        ..ExternalRow::default()
    };
    change(&window, |pane| pane.rows = ModelRc::new(VecModel::from(vec![row])));
    labelled(&window, "More for item")[0].invoke_accessible_default_action();
    mock_elapsed_time(Duration::from_millis(50));
    assert_eq!(titles(&window), ["go"]);
    change(&window, |pane| pane.rows = ModelRc::new(VecModel::from(Vec::new())));
    mock_elapsed_time(Duration::from_millis(50));
    press(&window, Key::DownArrow);
    press(&window, Key::Return);
    assert_eq!(titles(&window), Vec::<String>::new());
}

/// 系統的右鍵選單跟主題不搭，畫面裡不能再用
#[test]
fn no_screen_uses_the_system_context_menu() {
    fn scan(folder: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                scan(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "slint") {
                let text = fs::read_to_string(&path).unwrap();
                let banned = ["ContextMenuArea", "MenuItem", "MenuSeparator", "MenuBar"];
                found.extend(
                    banned
                        .iter()
                        .filter(|word| text.contains(*word))
                        .map(|word| format!("{}: {word} (use `PopupMenu` in ui/controls/popup)", path.display())),
                );
            }
        }
    }
    let mut found = Vec::new();
    scan(&Path::new(env!("CARGO_MANIFEST_DIR")).join("ui"), &mut found);
    assert_eq!(found, Vec::<String>::new());
}
