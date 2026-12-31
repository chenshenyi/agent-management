//! 拖曳與右鍵「加到對話」在真的視窗上走一遍。

use crate::gui::addons::tab;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::{ComponentHandle as _, LogicalPosition, LogicalSize, Model as _};

use super::escape;
use crate::actions::web::{bookmarks, pages};
use crate::actions::{quick, session, todo, worktree};
use crate::gui::flow_tests::{Stage, git};
use crate::gui::inspector;
use crate::gui::layout_tests::find::{center, choose_at, hold, release};
use crate::gui::ui::{Attach, DialogKind, Dialogs, ReferDrag, TreeDrag};
use crate::gui::web::place;
use crate::model::quick::{Definition, Job};
use am_webview::Frame;

const ADD: &str = "Add to the conversation";

struct Scene {
    stage: Stage,
    shop: PathBuf,
    id: String,
}

impl Scene {
    /// 一個 repo 與它的一段對話，兩邊側欄都開著，停在文件分頁
    fn new() -> Self {
        let stage = Stage::new();
        stage.window.window().set_size(LogicalSize::new(1200.0, 700.0));
        stage.page().set_left_open(true);
        stage.page().set_right_open(true);
        let shop = stage.repository("shop");
        let id = session::create(&stage.gui.context.borrow(), &shop, "Pay page", "").unwrap().id;
        let scene = Self { stage, shop, id };
        scene.scan();
        scene.stage.gui.select_now(&format!("session:{}", scene.id));
        scene.tab("files");
        scene
    }

    /// 重新掃描並等側欄放好（不跑定時工作）
    fn scan(&self) {
        let gui = &self.stage.gui;
        let found = worktree::snapshot(&gui.context.borrow()).unwrap();
        gui.snapshot.replace(Arc::new(found));
        gui.refresh();
        let id = format!("session:{}", self.id);
        self.stage.wait("the sidebar", |stage| {
            stage.gui.show_frame();
            stage.gui.last_lines.borrow().iter().any(|line| line.item.key() == id)
                && stage.window.get_rows().row_count() > 0
        });
    }

    /// 側欄重讀一次，等結果放上畫面
    fn reread(&self) {
        let gui = &self.stage.gui;
        gui.refresh();
        self.stage.wait("the reread", |stage| {
            stage.gui.show_frame();
            !stage.gui.refreshing.get()
        });
    }

    fn tab(&self, name: &str) {
        self.stage.wait("the folder", |stage| stage.gui.inspector.borrow().directory().is_some());
        tab::select(&self.stage.gui, name);
        self.stage.settled();
        mock_elapsed_time(Duration::from_millis(50));
    }

    /// 中間區的左邊界與右邊界
    fn edges(&self) -> (f32, f32) {
        let left = self.stage.window.get_middle_x();
        (left, left + self.stage.window.get_middle_width())
    }

    fn middle(&self) -> LogicalPosition {
        let window = &self.stage.window;
        let y = window.get_middle_y() + window.get_middle_height() / 2.0;
        LogicalPosition::new(window.get_middle_x() + window.get_middle_width() / 2.0, y)
    }

    /// 側欄裡寫著 `label` 的地方
    fn left(&self, label: &str) -> LogicalPosition {
        let edge = self.edges().0;
        self.find(label, |x| x < edge)
    }

    /// 右側欄裡寫著 `label` 的地方
    fn right(&self, label: &str) -> LogicalPosition {
        let edge = self.edges().1;
        self.find(label, |x| x >= edge)
    }

    fn find(&self, label: &str, wanted: impl Fn(f32) -> bool) -> LogicalPosition {
        let mut found = ElementHandle::find_by_accessible_label(&self.stage.window, label);
        let one = found.find(|one| wanted(one.absolute_position().x) && one.size().width > 0.0);
        center(&one.unwrap_or_else(|| panic!("{label} is not there")))
    }

    fn drag(&self, from: LogicalPosition, to: LogicalPosition) {
        hold(&self.stage.window, from, to);
        mock_elapsed_time(Duration::from_millis(50));
        release(&self.stage.window, to);
        mock_elapsed_time(Duration::from_millis(50));
    }

    fn tags(&self) -> Vec<(String, String)> {
        let quotes = self.stage.window.global::<Attach<'_>>().get_quotes();
        quotes.iter().map(|one| (one.label.to_string(), one.text.to_string())).collect()
    }

    /// 等標籤的內容讀到，回傳每一顆送出的內容
    fn read(&self, count: usize) -> Vec<String> {
        self.stage.wait("the references", |_| {
            let tags = self.tags();
            tags.len() == count && tags.iter().all(|(_, text)| !text.is_empty())
        });
        self.tags().into_iter().map(|(_, text)| text).collect()
    }

    fn dragging(&self) -> bool {
        self.stage.window.global::<ReferDrag<'_>>().get_active()
    }
}

#[test]
fn a_file_row_dragged_to_the_middle_becomes_one_tag_and_stays_on_disk() {
    let scene = Scene::new();
    fs::create_dir_all(scene.shop.join("docs")).unwrap();
    scene.tab("files");
    scene.drag(scene.right("a.txt"), scene.middle());
    let text = &scene.read(1)[0];
    assert!(text.contains("a.txt") && !text.contains("one"), "{text}");
    assert!(scene.shop.join("a.txt").is_file(), "dragging out must not move the file");
    assert!(!scene.dragging());
    // 同一個不重複
    scene.drag(scene.right("a.txt"), scene.middle());
    assert_eq!(scene.tags().len(), 1);
    scene.drag(scene.right("docs"), scene.middle());
    assert!(scene.read(2)[1].contains("docs"));
}

#[test]
fn letting_go_elsewhere_or_pressing_escape_adds_nothing() {
    let scene = Scene::new();
    let row = scene.right("a.txt");
    scene.drag(row, LogicalPosition::new(5.0, 690.0));
    assert_eq!(scene.tags(), []);
    hold(&scene.stage.window, row, scene.middle());
    assert!(scene.dragging());
    assert!(escape(&scene.stage.window));
    release(&scene.stage.window, scene.middle());
    assert_eq!(scene.tags(), []);
    assert!(!scene.dragging() && !escape(&scene.stage.window));
}

#[test]
fn the_web_view_gives_way_while_something_is_dragged() {
    let scene = Scene::new();
    let frame = Frame { x: 300.0, y: 100.0, width: 200.0, height: 200.0 };
    assert!(place::free(&scene.stage.window, frame));
    hold(&scene.stage.window, scene.right("a.txt"), scene.middle());
    assert!(!place::free(&scene.stage.window, frame));
    release(&scene.stage.window, scene.middle());
    assert!(place::free(&scene.stage.window, frame));
}

#[test]
fn sessions_and_web_pages_are_dragged_from_the_sidebar() {
    let scene = Scene::new();
    let page = pages::open(&scene.stage.gui.context.borrow(), &scene.shop, "example.com/page").unwrap();
    scene.scan();
    let label = page.label();
    scene.stage.wait("the page in the sidebar", |stage| {
        stage.gui.show_frame();
        ElementHandle::find_by_accessible_label(&stage.window, &label).next().is_some()
    });
    // 拖到一半側欄重讀：按著的那一行要還在，放開才收得到
    let from = scene.left("Pay page");
    hold(&scene.stage.window, from, scene.middle());
    // 那張卡片的 agent 清單也變了
    session::create(&scene.stage.gui.context.borrow(), &scene.shop, "Another", "").unwrap();
    scene.reread();
    release(&scene.stage.window, scene.middle());
    assert!(scene.read(1)[0].contains(&format!("show {}", scene.id)));
    scene.drag(scene.left(&label), scene.middle());
    assert!(scene.read(2)[1].contains("example.com/page"));
}

#[test]
fn a_worktree_moves_inside_the_sidebar_and_is_a_reference_outside_it() {
    let scene = Scene::new();
    let side = scene.stage.folder("side");
    git(&scene.shop, &["worktree", "add", "-q", "-b", "side", &side.display().to_string()]);
    worktree::add_root(&scene.stage.gui.context.borrow(), &scene.shop).unwrap();
    scene.scan();
    scene.stage.wait("the worktree", |stage| {
        stage.gui.show_frame();
        ElementHandle::find_by_accessible_label(&stage.window, "side").next().is_some()
    });
    let (card, repository) = (scene.left("side"), scene.left("shop"));
    hold(&scene.stage.window, card, repository);
    assert!(!scene.dragging());
    assert!(scene.stage.window.global::<TreeDrag<'_>>().get_key().ends_with("side"));
    release(&scene.stage.window, repository);
    assert_eq!(scene.tags(), []);
    scene.drag(card, scene.middle());
    assert!(scene.read(1)[0].contains("side"));
}

#[test]
fn a_folder_without_a_session_opens_the_new_session_dialog() {
    let scene = Scene::new();
    let other = scene.stage.repository("other");
    scene.stage.open(&other, "files");
    mock_elapsed_time(Duration::from_millis(50));
    scene.drag(scene.right("a.txt"), scene.middle());
    assert_eq!(scene.stage.window.global::<Dialogs<'_>>().get_kind(), DialogKind::Session);
    assert!(scene.read(1)[0].contains("a.txt"));
}

#[test]
fn the_context_menu_adds_the_same_thing() {
    let scene = Scene::new();
    choose_at(&scene.stage.window, scene.right("a.txt"), ADD);
    assert!(scene.read(1)[0].contains("a.txt"));
    choose_at(&scene.stage.window, scene.left("Pay page"), ADD);
    assert!(scene.read(2)[1].contains(&format!("show {}", scene.id)));
}

#[test]
fn dropping_over_an_open_file_returns_to_the_conversation() {
    let scene = Scene::new();
    inspector::show_file(&scene.stage.gui, &scene.shop.join("a.txt"), 0);
    scene.stage.wait("the file", |stage| !stage.page().get_view_path().is_empty());
    mock_elapsed_time(Duration::from_millis(50));
    assert_ne!(scene.stage.window.get_page(), 0, "the file takes the middle");
    scene.drag(scene.right("a.txt"), scene.middle());
    scene.read(1);
    assert_eq!(scene.stage.window.get_page(), 0);
}

#[test]
fn dropping_over_a_web_page_returns_to_the_conversation() {
    let scene = Scene::new();
    let page = pages::open(&scene.stage.gui.context.borrow(), &scene.shop, "example.com/page").unwrap();
    scene.scan();
    scene.stage.gui.select_now(&format!("web:{}", page.id));
    scene.tab("files");
    scene.drag(scene.right("a.txt"), scene.middle());
    assert!(scene.read(1)[0].contains("a.txt"));
    assert_eq!(*scene.stage.gui.selected.borrow(), format!("session:{}", scene.id));
}

#[test]
fn a_message_is_not_sent_when_what_it_quotes_is_gone() {
    let scene = Scene::new();
    // 信任過的資料夾，送出才不會先問
    let home = scene.stage.gui.context.borrow().local.home.clone();
    let shop = scene.shop.display().to_string();
    let trusted = serde_json::json!({"projects": {shop: {"hasTrustDialogAccepted": true}}});
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join(".claude.json"), trusted.to_string()).unwrap();
    scene.drag(scene.right("a.txt"), scene.middle());
    scene.read(1);
    fs::remove_file(scene.shop.join("a.txt")).unwrap();
    scene.stage.window.invoke_send("look".into());
    scene.stage.wait("the refusal", |stage| !stage.window.get_message().is_empty());
    let said = scene.stage.window.get_message();
    assert!(said.contains("a.txt"), "{said}");
    assert_eq!(scene.tags().len(), 1, "the tag stays");
    assert!(scene.stage.gui.context.borrow().store.holder(&scene.id).unwrap().is_none());
}

/// 每個分頁列出來的東西帶著它的引用
#[test]
fn rows_of_each_tab_say_what_they_are() {
    let scene = Scene::new();
    let (shop, file) = (&scene.shop, scene.shop.join("a.txt"));
    {
        let context = scene.stage.gui.context.borrow();
        todo::add(&context, shop, todo::New { text: "Fix it", ..todo::New::default() }).unwrap();
        let job = Job::Terminal { command: "make".to_owned(), close: false };
        let definition = Definition {
            name: "Run".to_owned(),
            directory: shop.clone(),
            job,
            schedule: None,
            catch_up: false,
            only_if: String::new(),
        };
        quick::save(&context, None, definition).unwrap();
        bookmarks::add(&context, shop, "Wiki", "example.com/a").unwrap();
    }
    fs::write(shop.join("CLAUDE.md"), "Use tabs").unwrap();
    fs::write(&file, "two\n").unwrap();
    for (tab, kind) in [
        ("files", "file:"),
        ("git", "change:"),
        ("history", "commit:"),
        ("todo", "todo:"),
        ("quick", "quick:"),
        ("bookmarks", "bookmark:"),
        ("memory", "memory:"),
    ] {
        scene.tab(tab);
        let page = scene.stage.page();
        let (upper, lower, bottom) = (page.get_external_rows(), page.get_external_lower(), page.get_external_bottom());
        let shown = upper.iter().chain(lower.iter()).chain(bottom.iter());
        let found: Vec<String> = shown.map(|row| row.refer.to_string()).collect();
        assert!(found.iter().any(|one| one.starts_with(kind)), "{tab}: {found:?}");
    }
    assert!(Path::new(&file).is_file());
}
