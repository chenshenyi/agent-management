//! 側欄的網頁列：開、換、關。測試不在主執行緒上，做不出真的網頁元件，這裡看的是畫面的狀態。

use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, Model as _};

use super::{act, record, row_action};
use crate::actions::plugins;
use crate::actions::session;
use crate::actions::web::pages;
use crate::actions::worktree;
use crate::gui::chrome::said;
use crate::gui::flow_tests::Stage;
use crate::gui::layout_tests::find::{center, click};
use crate::gui::main::events::{self, session_key};
use crate::gui::tick;
use crate::gui::ui::{RowKind, Web as Page};
use crate::model::panel::Web;
use crate::model::web::page::Page as Saved;
use am_webview::State as Shown;

const DEV: &str = "http://localhost:5173";

fn open(stage: &Stage, folder: &Path, address: &str) -> Saved {
    act(&stage.gui, Web::Open { address: address.to_owned(), directory: folder.to_path_buf() });
    let current = shown(stage);
    pages::get(&stage.gui.context.borrow(), &current).unwrap()
}

/// 正在看哪一頁
fn shown(stage: &Stage) -> String {
    stage.window.global::<Page<'_>>().get_current().to_string()
}

fn address(stage: &Stage) -> String {
    stage.window.global::<Page<'_>>().get_address().to_string()
}

/// 側欄卡片裡的每一列：是不是網頁、名稱
fn rows(stage: &Stage) -> Vec<(bool, String)> {
    let cards = stage.window.get_rows();
    cards
        .iter()
        .flat_map(|card| card.agents.iter().collect::<Vec<_>>())
        .map(|one| (one.kind == RowKind::Page, one.label.into()))
        .collect()
}

fn wait_for_rows(stage: &Stage, expected: &[(bool, &str)]) {
    let limit = Instant::now() + Duration::from_secs(20);
    let expected: Vec<_> = expected.iter().map(|(web, label)| (*web, (*label).to_owned())).collect();
    stage.gui.refresh();
    while rows(stage) != expected {
        assert!(Instant::now() < limit, "{:?}", rows(stage));
        tick::finish_jobs(&stage.gui);
        stage.gui.show_frame();
        // 正在讀的時候再要求一次，讀到的會被丟掉
        if !stage.gui.refreshing.get() {
            stage.gui.refresh();
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn watched(stage: &Stage, name: &str) -> PathBuf {
    let folder = stage.folder(name);
    worktree::add_root(&stage.gui.context.borrow(), &folder).unwrap();
    let snapshot = worktree::snapshot(&stage.gui.context.borrow()).unwrap();
    stage.gui.snapshot.replace(snapshot.into());
    folder
}

#[test]
fn each_page_is_a_row_in_its_folder_and_comes_back_when_selected() {
    let stage = Stage::new();
    let (shop, docs) = (watched(&stage, "shop"), watched(&stage, "docs"));
    let session = session::create(&stage.gui.context.borrow(), &shop, "Fix it", "").unwrap();
    let first = open(&stage, &shop, "localhost:5173");
    let second = open(&stage, &docs, "example.com");
    assert_eq!((shown(&stage), address(&stage).as_str()), (second.id, "https://example.com"));
    // session 在前，網頁接在後面，都在自己的資料夾裡
    wait_for_rows(&stage, &[(true, "https://example.com"), (false, "Fix it"), (true, DEV)]);

    // 再開一次同一個網址，回到原本那一頁
    assert_eq!(open(&stage, &shop, "localhost:5173").id, first.id);
    assert_eq!(address(&stage), DEV);

    // 選到 session 或資料夾就不顯示網頁，選回來還在
    stage.gui.select_now(&session_key(&session.id));
    assert_eq!(shown(&stage), "");
    act(&stage.gui, Web::Show { id: None });
    assert_eq!(shown(&stage), first.id, "the one looked at last");

    // 開檔案時蓋掉，關掉檔案後回來
    stage.window.set_page(2);
    assert!(!super::visible(&stage.window));
    events::show_main(&stage.gui);
    assert!(super::visible(&stage.window) && shown(&stage) == first.id);

    let now = Shown { address: DEV.to_owned(), title: "Shop".to_owned(), ..Shown::default() };
    record(&stage.gui, &first.id, &now);
    wait_for_rows(&stage, &[(true, "https://example.com"), (false, "Fix it"), (true, "Shop")]);
}

#[test]
fn closing_a_page_selects_its_folder_and_leaves_the_others() {
    let stage = Stage::new();
    let shop = watched(&stage, "shop");
    let first = open(&stage, &shop, "localhost:5173");
    act(&stage.gui, Web::New { directory: PathBuf::new() });
    let blank = shown(&stage);
    let made = pages::get(&stage.gui.context.borrow(), &blank).unwrap();
    assert_eq!((made.address.as_str(), &made.directory), ("", &shop), "the folder of the page shown before");

    // 右鍵關掉沒在看的，不換畫面
    row_action(&stage.gui, &first.id, "close");
    assert_eq!(shown(&stage), blank);
    act(&stage.gui, Web::Close { id: None });
    assert_eq!(shown(&stage), "");
    assert_eq!(*stage.gui.selected.borrow(), format!("dir:{}", shop.display()));
    assert_eq!(pages::list(&stage.gui.context.borrow()).unwrap(), []);
    act(&stage.gui, Web::Close { id: None });
    assert_eq!(said::text(&stage.window), "No web page is open");
}

#[test]
fn removing_the_extension_hides_the_pages_but_keeps_them() {
    let stage = Stage::new();
    let shop = watched(&stage, "shop");
    let page = open(&stage, &shop, "localhost:5173");
    let turn = |on: bool| {
        plugins::set_enabled(&stage.gui.context.borrow(), &["webview".to_owned()], on).unwrap();
        stage.gui.context.borrow_mut().refresh();
        stage.gui.fill_form();
    };
    turn(false);
    assert_eq!((shown(&stage), stage.gui.selected.borrow().as_str()), (String::new(), ""));
    wait_for_rows(&stage, &[]);
    turn(true);
    wait_for_rows(&stage, &[(true, DEV)]);
    act(&stage.gui, Web::Show { id: None });
    assert_eq!(shown(&stage), page.id);
}

/// 側欄裡的第幾列（session 與網頁，由上往下）
fn click_row(stage: &Stage, at: usize) {
    let row = ElementHandle::find_by_element_type_name(&stage.window, "AgentLine").nth(at).unwrap();
    click(&stage.window, center(&row));
}

#[test]
fn clicking_the_rows_switches_between_pages_and_sessions() {
    let stage = Stage::new();
    let shop = watched(&stage, "shop");
    let session = session::create(&stage.gui.context.borrow(), &shop, "Fix it", "").unwrap();
    let page = open(&stage, &shop, "localhost:5173");
    stage.gui.select_now("");
    wait_for_rows(&stage, &[(false, "Fix it"), (true, DEV)]);
    click_row(&stage, 1);
    assert_eq!(shown(&stage), page.id);
    click_row(&stage, 0);
    assert_eq!((shown(&stage), stage.gui.selected.borrow().clone()), (String::new(), session_key(&session.id)));
    // 中間正開著檔案
    stage.window.set_page(2);
    click_row(&stage, 1);
    assert_eq!((shown(&stage), stage.window.get_page()), (page.id, 0));
}

#[test]
fn a_typed_address_is_kept_even_when_it_does_not_open() {
    let stage = Stage::new();
    let shop = watched(&stage, "shop");
    let blank = open(&stage, &shop, "localhost:1").id;
    act(&stage.gui, Web::New { directory: shop });
    let typed = shown(&stage);
    stage.window.global::<Page<'_>>().invoke_go("localhost:5173".into());
    stage
        .wait("the address", |one| pages::get(&one.gui.context.borrow(), &typed).is_ok_and(|page| page.address == DEV));
    act(&stage.gui, Web::Show { id: Some(blank) });
    act(&stage.gui, Web::Show { id: Some(typed) });
    assert_eq!(address(&stage), DEV);
}
