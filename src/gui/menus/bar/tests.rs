//! 選單列的內容、狀態與每一項做的事。`NSMenu` 本身只能在主執行緒建，這裡不碰。

use slint::ComponentHandle as _;

use super::run::run;
use super::status::{Dialog, Facts, Session, facts, status};
use super::{Action, Row, describe};
use crate::actions::plugins::set_enabled;
use crate::gui::addons::tab::panes;
use crate::gui::flow_tests::Stage;
use crate::gui::inspector;
use crate::gui::ui::Inspector;
use crate::model::menubar::Command;
use crate::model::panel::EditAction;

/// 一欄的名稱與快捷鍵；分頁與分隔線寫成固定的字
fn listed(stage: &Stage) -> Vec<(String, Vec<String>)> {
    let columns = describe(&stage.gui).into_iter();
    let rows = |rows: Vec<Row>| {
        let one = |row| match row {
            Row::Separator => "-".to_owned(),
            Row::Services => "Services".to_owned(),
            Row::Item { action: Action::Tab(name), .. } => format!("tab:{name}"),
            Row::Item { title, key, .. } => key.map_or_else(|| title.clone(), |key| format!("{title} [{}]", key.label)),
        };
        rows.into_iter().map(one).collect()
    };
    columns.map(|column| (column.title, rows(column.rows))).collect()
}

#[test]
fn the_bar_lists_the_menus_in_the_order_macos_uses() {
    let stage = Stage::new();
    let found = listed(&stage);
    let titles: Vec<_> = found.iter().map(|one| one.0.as_str()).collect();
    assert_eq!(titles, ["Agent Management", "File", "Edit", "View", "Session", "Window", "Help"]);
    let column = |title: &str| found.iter().find(|one| one.0 == title).unwrap().1.clone();
    assert_eq!(
        column("Agent Management"),
        [
            "About Agent Management",
            "-",
            "Settings… [Cmd+,]",
            "Extensions…",
            "-",
            "Services",
            "-",
            "Hide Agent Management [Cmd+H]",
            "Hide Others [Cmd+Option+H]",
            "Show All",
            "-",
            "Quit Agent Management [Cmd+Q]",
        ]
    );
    assert_eq!(
        column("Edit"),
        [
            "Undo [Cmd+Z]",
            "Redo [Shift+Cmd+Z]",
            "-",
            "Cut [Cmd+X]",
            "Copy [Cmd+C]",
            "Paste [Cmd+V]",
            "Select All [Cmd+A]",
            "-",
            "Find in this file [Cmd+F]",
        ]
    );
    assert!(column("View").contains(&"tab:files".to_owned()));
}

#[test]
fn items_of_a_removed_extension_are_not_listed() {
    let stage = Stage::new();
    let removed = ["webview", "jump", "usage"].map(str::to_owned);
    set_enabled(&stage.gui.context.borrow(), &removed, false).unwrap();
    stage.gui.context.borrow_mut().refresh();
    let found = listed(&stage).into_iter().flat_map(|one| one.1).collect::<Vec<_>>();
    for gone in ["New web page", "Jump to… [Cmd+K]", "Usage"] {
        assert!(!found.contains(&gone.to_owned()), "{gone} in {found:?}");
    }
}

#[test]
fn what_can_be_chosen_follows_what_is_on_screen() {
    let state = |command, facts: &Facts| status(&Action::Command(command), facts);
    let empty = Facts { left: true, ..Facts::default() };
    for command in [Command::NewSession, Command::NewTerminal, Command::NewWorktree, Command::Stop, Command::Find] {
        assert!(!state(command, &empty).enabled, "{command:?}");
    }
    assert!(state(Command::Settings, &empty).enabled);
    assert_eq!(state(Command::LeftSidebar, &empty).title.as_deref(), Some("Collapse left sidebar"));

    let running = Session { running: true, in_terminal: false, quiet: true };
    let busy = Facts { place: "repository".into(), folder: true, session: Some(running), ..Facts::default() };
    for command in [Command::NewSession, Command::NewWorktree, Command::Stop, Command::Rename, Command::NewTerminal] {
        assert!(state(command, &busy).enabled, "{command:?}");
    }
    assert!(state(Command::Mute, &busy).checked);
    assert_eq!(state(Command::ViewInTerminal, &busy).title.as_deref(), Some("Stop and view in terminal"));

    // 對話框開著：背後的不能按，編輯與結束可以
    let asking = Facts { dialog: Dialog::Other, ..busy };
    for command in [Command::NewSession, Command::Stop, Command::Settings, Command::Close, Command::JumpPlaces] {
        assert!(!state(command, &asking).enabled, "{command:?}");
    }
    for command in [Command::Copy, Command::Paste, Command::Quit] {
        assert!(state(command, &asking).enabled, "{command:?}");
    }
}

/// 看 log 時 Cmd+F 打開它的尋找欄，再按一次焦點回到那裡；離開之後不能按
#[test]
fn find_looks_in_the_log_that_is_shown() {
    let stage = Stage::new();
    let find = Action::Command(Command::Find);
    let now = || status(&find, &facts(&stage.gui, &stage.window, false));
    assert!(!now().enabled);
    inspector::example_log(&stage.gui, &["build", "error: one", "ok", "error: two"]);
    assert_eq!((now().enabled, now().title.as_deref()), (true, Some("Find in this log")));

    let page = stage.page();
    for asked in 1..3 {
        run(&stage.gui, &find);
        assert!(page.get_view_finding());
        assert_eq!(page.get_view_asked(), asked);
    }
    // 命令列：同樣的字再找一次是下一處
    for found in ["1 of 2", "2 of 2", "1 of 2"] {
        inspector::edit_file(&stage.gui, EditAction::Find, Some("error"));
        assert_eq!(page.get_view_found(), found);
    }
    stage.window.set_page(0);
    assert!(!now().enabled);
}

#[test]
fn choosing_an_item_does_what_the_button_does() {
    let stage = Stage::new();
    let folder = stage.repository("shop");
    stage.open(&folder, "files");
    let act = |command| run(&stage.gui, &Action::Command(command));
    let inspector = stage.window.global::<Inspector<'_>>();
    let was = inspector.get_left_open();
    assert!(!act(Command::LeftSidebar));
    assert_eq!(inspector.get_left_open(), !was);
    for (command, page) in [(Command::Waiting, 4), (Command::Waiting, 0), (Command::Usage, 3), (Command::Usage, 0)] {
        act(command);
        assert_eq!(stage.window.get_page(), page, "{command:?}");
    }
    // 設定按第二次不收起來
    act(Command::Settings);
    act(Command::Settings);
    assert_eq!(stage.window.get_page(), 1);
    act(Command::Waiting);
    assert_eq!(stage.window.get_page(), 4);
    act(Command::Waiting);
    run(&stage.gui, &Action::Tab("search".into()));
    assert_eq!(panes::ids(&inspector), ["search"]);
    // 中間開著別的頁面：先收掉它
    for command in [Command::Settings, Command::Extensions, Command::Shortcuts, Command::Waiting, Command::Usage] {
        act(command);
        assert_ne!(stage.window.get_page(), 0, "{command:?}");
        assert!(!act(Command::Close), "{command:?}");
        assert_eq!(stage.window.get_page(), 0, "{command:?}");
    }
    // 中間沒有東西可以收：關的是視窗
    assert!(act(Command::Close));
}
