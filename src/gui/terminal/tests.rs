//! 側欄的終端機列：開、換、關、結束。測試不在主執行緒上，做不出真的終端機畫面，shell 用 `Live::running` 放進去。

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle as _, Model as _};

use super::live::Live;
use super::{act, busy, heard, pump, row_action, warning, write_titles};
use crate::actions::web::terminals;
use crate::actions::{plugins, session, worktree};
use crate::gui::chrome::{quit, said};
use crate::gui::flow_tests::Stage;
use crate::gui::layout_tests::find::{center, click};
use crate::gui::main::events::{self, session_key};
use crate::gui::ui::{DialogKind, Dialogs, RowKind, Terminal as Page, Web};
use crate::gui::{tick, web};
use crate::model::panel::{Terminal as Request, Web as Browse};
use am_terminal::Size;
use am_webview::Message;

fn shown(stage: &Stage) -> String {
    stage.window.global::<Page<'_>>().get_current().into()
}

fn note(stage: &Stage) -> String {
    stage.window.global::<Page<'_>>().get_note().into()
}

fn dialog(stage: &Stage) -> DialogKind {
    stage.window.global::<Dialogs<'_>>().get_kind()
}

fn open(stage: &Stage, folder: &Path) -> String {
    act(&stage.gui, Request::New { directory: folder.to_path_buf() });
    shown(stage)
}

/// 換成跑著 `script` 的
fn run(stage: &Stage, id: &str, script: &str) {
    drop(stage.gui.terminal.live.borrow_mut().insert(id.to_owned(), Rc::new(Live::running(script))));
}

fn until(stage: &Stage, done: impl Fn(&Stage) -> bool) {
    let limit = Instant::now() + Duration::from_secs(20);
    while !done(stage) {
        assert!(Instant::now() < limit, "never happened");
        pump(&stage.gui);
        tick::finish_jobs(&stage.gui);
        stage.gui.show_frame();
        // 正在讀的時候再要求一次，讀到的會被丟掉
        if !stage.gui.refreshing.get() {
            stage.gui.refresh();
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// 側欄卡片裡的每一列
fn rows(stage: &Stage) -> Vec<(RowKind, String)> {
    let cards = stage.window.get_rows();
    let agents = cards.iter().flat_map(|card| card.agents.iter().collect::<Vec<_>>());
    agents.map(|one| (one.kind, one.label.into())).collect()
}

fn wait_for_rows(stage: &Stage, expected: &[(RowKind, &str)]) {
    let expected: Vec<_> = expected.iter().map(|(kind, label)| (*kind, (*label).to_owned())).collect();
    until(stage, |one| rows(one) == expected);
}

fn watched(stage: &Stage, name: &str) -> PathBuf {
    let folder = stage.folder(name);
    worktree::add_root(&stage.gui.context.borrow(), &folder).unwrap();
    let snapshot = worktree::snapshot(&stage.gui.context.borrow()).unwrap();
    stage.gui.snapshot.replace(snapshot.into());
    folder
}

fn click_row(stage: &Stage, at: usize) {
    let row = ElementHandle::find_by_element_type_name(&stage.window, "AgentLine").nth(at).unwrap();
    click(&stage.window, center(&row));
}

#[test]
fn clicking_the_rows_switches_between_sessions_pages_and_terminals() {
    let stage = Stage::new();
    let shop = watched(&stage, "shop");
    let session = session::create(&stage.gui.context.borrow(), &shop, "Fix it", "").unwrap();
    let first = open(&stage, &shop);
    act(&stage.gui, Request::New { directory: PathBuf::new() });
    let second = shown(&stage);
    web::act(&stage.gui, Browse::Open { address: "localhost:5173".to_owned(), directory: shop });
    let page = |one: &Stage| !one.window.global::<Web<'_>>().get_current().is_empty();
    assert!(shown(&stage).is_empty() && page(&stage));
    wait_for_rows(
        &stage,
        &[
            (RowKind::Session, "Fix it"),
            (RowKind::Page, "http://localhost:5173"),
            (RowKind::Terminal, "Terminal 1"),
            (RowKind::Terminal, "Terminal 2"),
        ],
    );
    click_row(&stage, 2);
    assert!(shown(&stage) == first && !page(&stage), "only one of them is in the middle");
    click_row(&stage, 3);
    assert_eq!(shown(&stage), second);
    click_row(&stage, 1);
    assert!(shown(&stage).is_empty() && page(&stage));
    click_row(&stage, 0);
    assert_eq!((shown(&stage), stage.gui.selected.borrow().clone()), (String::new(), session_key(&session.id)));

    // 中間正開著檔案
    stage.window.set_page(2);
    click_row(&stage, 2);
    assert_eq!((shown(&stage), stage.window.get_page()), (first, 0));
    act(&stage.gui, Request::Show { id: Some(second.clone()) });
    stage.window.set_page(2);
    events::show_main(&stage.gui);
    assert_eq!(shown(&stage), second, "it is still there after closing the file");
}

#[test]
fn closing_asks_only_while_a_program_is_running() {
    let stage = Stage::new();
    let shop = watched(&stage, "shop");
    let (busy_one, idle) = (open(&stage, &shop), open(&stage, &shop));
    row_action(&stage.gui, &idle, "close");
    assert_eq!((shown(&stage), dialog(&stage)), (String::new(), DialogKind::None));
    assert_eq!(*stage.gui.selected.borrow(), format!("dir:{}", shop.display()));

    // `-m` 讓裡面的程式有自己的群組，跟互動的 shell 一樣
    run(&stage, &busy_one, "set -m; sleep 600");
    until(&stage, |one| busy(&one.gui) == 1);
    assert!(warning(&stage.gui).contains("1 terminal"), "{}", warning(&stage.gui));
    // 結束 App 也先問
    assert!(!quit::allowed(&stage.gui));
    assert_eq!(dialog(&stage), DialogKind::Confirm);
    stage.window.global::<Dialogs<'_>>().set_kind(DialogKind::None);
    act(&stage.gui, Request::Close { id: Some(busy_one) });
    assert_eq!((dialog(&stage), terminals::list(&stage.gui.context.borrow()).unwrap().len()), (DialogKind::Confirm, 1));
    stage.window.global::<Dialogs<'_>>().invoke_confirm_action();
    assert_eq!((terminals::list(&stage.gui.context.borrow()).unwrap(), busy(&stage.gui)), (vec![], 0));
    assert!(quit::allowed(&stage.gui));
    act(&stage.gui, Request::Close { id: None });
    assert_eq!(said::text(&stage.window), "No terminal is open");
}

#[test]
fn a_shell_that_ends_closes_its_row_unless_it_failed_at_once() {
    let stage = Stage::new();
    let shop = watched(&stage, "shop");
    let failing = open(&stage, &shop);
    run(&stage, &failing, "echo broken; exit 7");
    until(&stage, |one| !note(one).is_empty());
    assert_eq!((note(&stage), shown(&stage)), ("The shell ended with code 7".to_owned(), failing.clone()));

    // 回到那一列就重新開一個
    act(&stage.gui, Request::New { directory: shop });
    let typed = shown(&stage);
    act(&stage.gui, Request::Show { id: Some(failing.clone()) });
    assert_eq!(note(&stage), "");
    run(&stage, &typed, "read line; exit 1");
    heard(&stage.gui, &typed, Message::Input(b"exit\r".to_vec()));
    until(&stage, |one| terminals::get(&one.gui.context.borrow(), &typed).is_err());
    assert_eq!(shown(&stage), failing, "closing another one does not change what is shown");
}

#[test]
fn a_title_set_inside_names_the_row() {
    let stage = Stage::new();
    let shop = watched(&stage, "shop");
    let id = open(&stage, &shop);
    heard(&stage.gui, &id, Message::Title("npm run dev".to_owned()));
    write_titles(&stage.gui);
    wait_for_rows(&stage, &[(RowKind::Terminal, "npm run dev")]);
    // 側欄的重讀可能比改名那件事的回報先到，標題晚一點才換
    until(&stage, |one| one.window.global::<Page<'_>>().get_title() == "npm run dev");
}

/// 網頁當掉、還在重新載入時送的會不見，也不會再有「畫好了」：要等它說好了才接著送
#[test]
fn output_waits_while_the_page_loads_again() {
    let live = Live::running("echo hi; exit 0");
    live.lost();
    let settle = Instant::now() + Duration::from_millis(500);
    while Instant::now() < settle {
        assert_eq!(live.pump(), None);
        thread::sleep(Duration::from_millis(5));
    }
    live.resize(Size { columns: 80, rows: 24 }, || {}).unwrap();
    assert_eq!(live.pump().map(|ended| ended.code), Some(0));
}

#[test]
fn a_new_shell_does_not_keep_the_name_of_what_ran_before() {
    let stage = Stage::new();
    let shop = watched(&stage, "shop");
    let made = terminals::open(&stage.gui.context.borrow(), &shop, None).unwrap();
    terminals::rename(&stage.gui.context.borrow(), &made.id, "npm run dev").unwrap();
    act(&stage.gui, Request::Show { id: Some(made.id) });
    assert_eq!(stage.window.global::<Page<'_>>().get_title(), "Terminal 1");
    wait_for_rows(&stage, &[(RowKind::Terminal, "Terminal 1")]);
}

#[test]
fn removing_the_extension_hides_the_rows_and_keeps_what_is_running() {
    let stage = Stage::new();
    let shop = watched(&stage, "shop");
    let id = open(&stage, &shop);
    run(&stage, &id, "set -m; sleep 600");
    until(&stage, |one| busy(&one.gui) == 1);
    let turn = |on: bool| {
        plugins::set_enabled(&stage.gui.context.borrow(), &["terminal".to_owned()], on).unwrap();
        stage.gui.context.borrow_mut().refresh();
        stage.gui.fill_form();
    };
    turn(false);
    assert_eq!((shown(&stage), busy(&stage.gui)), (String::new(), 1));
    wait_for_rows(&stage, &[]);
    act(&stage.gui, Request::Show { id: None });
    assert_eq!(shown(&stage), "");
    turn(true);
    wait_for_rows(&stage, &[(RowKind::Terminal, "Terminal 1")]);
}

/// 在視窗裡接手 session：腳本做完那一列就收掉，回到它的對話；不是本程式寫的腳本不跑
#[test]
fn a_session_taken_over_here_goes_back_to_its_conversation_when_it_ends() {
    let stage = Stage::new();
    let shop = watched(&stage, "shop");
    let (session, script) = {
        let context = stage.gui.context.borrow();
        let session = session::create(&context, &shop, "Fix it", "").unwrap();
        let script = context.store.cache_directory(&session.id).unwrap().join("open.command");
        fs::write(&script, "#!/bin/sh\nread line\n").unwrap();
        fs::set_permissions(&script, Permissions::from_mode(0o700)).unwrap();
        (session, script)
    };
    let request = |file: &Path| Request::Run {
        directory: shop.clone(),
        script: file.to_path_buf(),
        session: Some(session.id.clone()),
    };
    let strange = shop.join("evil.sh");
    fs::write(&strange, "#!/bin/sh\n").unwrap();
    act(&stage.gui, request(&strange));
    assert!(shown(&stage).is_empty() && terminals::list(&stage.gui.context.borrow()).unwrap().is_empty());

    act(&stage.gui, request(&script));
    let id = shown(&stage);
    wait_for_rows(&stage, &[(RowKind::Session, "Fix it"), (RowKind::Terminal, "Fix it")]);
    heard(&stage.gui, &id, Message::Size { columns: 80, rows: 24 });
    assert!(!warning(&stage.gui).is_empty(), "還在跑，結束 App 要先問");
    heard(&stage.gui, &id, Message::Input("\r".into()));
    until(&stage, |one| shown(one).is_empty());
    assert_eq!(*stage.gui.selected.borrow(), session_key(&session.id));
    wait_for_rows(&stage, &[(RowKind::Session, "Fix it")]);
}
