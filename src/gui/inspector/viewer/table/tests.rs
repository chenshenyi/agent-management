use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;

use slint::{ComponentHandle as _, Model as _};

use super::super::super::{follow_selection, reload_view, show_file, show_source};
use super::{follow, request};
use crate::gui::chrome::said;
use crate::gui::dialogs::Confirm;
use crate::gui::flow_tests::Stage;
use crate::gui::layout_tests::find::status;
use crate::gui::main::features;
use crate::gui::ui::{Dialogs, Inspector, Sheet};
use am_table::View;

fn sheet(stage: &Stage) -> Sheet<'_> {
    stage.window.global::<Sheet<'_>>()
}

fn cells(stage: &Stage) -> Vec<Vec<String>> {
    sheet(stage).get_rows().iter().map(|row| row.cells.iter().map(|one| one.text.to_string()).collect()).collect()
}

fn open(stage: &Stage, file: &Path) {
    show_file(&stage.gui, file, 0);
    stage.wait("the table", |stage| sheet(stage).get_kind() > 0);
}

/// 等到檔案是這個內容，而且畫面也重讀好了
fn saved(stage: &Stage, file: &Path, wanted: &str) {
    stage.wait(wanted, |_| fs::read_to_string(file).unwrap() == wanted);
    stage.pump_for_a_moment();
}

fn csv(stage: &Stage, text: &str) -> PathBuf {
    let folder = stage.folder("shop");
    stage.gui.selected.replace(format!("dir:{}", folder.display()));
    follow_selection(&stage.gui, true);
    let file = folder.join("list.csv");
    fs::write(&file, text).unwrap();
    open(stage, &file);
    file
}

#[test]
fn a_typed_value_is_saved_when_another_cell_is_picked_and_can_be_undone() {
    let stage = Stage::new();
    let file = csv(&stage, "name,qty\npen,1\nink,20\n");
    let page = sheet(&stage);
    assert_eq!(cells(&stage), [["pen", "1"], ["ink", "20"]]);
    page.invoke_select(0, 1);
    assert_eq!((page.get_draft().as_str(), page.get_locked().as_str()), ("1", ""));
    page.set_draft("7".into());
    page.invoke_select(1, 0);
    assert_eq!((page.get_row(), page.get_column(), page.get_draft().as_str()), (1, 0, "ink"));
    saved(&stage, &file, "name,qty\npen,7\nink,20\n");
    // 重讀之後還停在原本選的格子，剛改過的也不會被當成別人改的
    assert_eq!((page.get_row(), page.get_column()), (1, 0));
    page.set_draft("blue, ink".into());
    page.invoke_save();
    saved(&stage, &file, "name,qty\npen,7\n\"blue, ink\",20\n");
    assert_eq!(page.get_problem(), "");
    page.invoke_undo();
    saved(&stage, &file, "name,qty\npen,7\nink,20\n");
    assert!(!page.get_can_undo());
    // 標題也是一格
    page.invoke_select(-2, 1);
    page.set_draft("count".into());
    page.invoke_save();
    saved(&stage, &file, "name,count\npen,7\nink,20\n");
    // 沒改就離開什麼都不寫；改了就先存
    page.invoke_select(0, 0);
    page.set_draft("nib".into());
    stage.window.global::<Inspector<'_>>().invoke_close_view();
    saved(&stage, &file, "name,count\nnib,7\nink,20\n");
    // 別的事正在做：關掉時照樣存
    open(&stage, &file);
    let (release, wait) = mpsc::channel::<()>();
    assert!(stage.gui.spawn("busy", move |_| wait.recv().unwrap(), |_, ()| {}));
    page.invoke_select(1, 0);
    page.set_draft("red".into());
    stage.window.global::<Inspector<'_>>().invoke_close_view();
    saved(&stage, &file, "name,count\nnib,7\nred,20\n");
    release.send(()).unwrap();
}

#[test]
fn a_file_changed_meanwhile_is_not_overwritten() {
    let stage = Stage::new();
    let file = csv(&stage, "name,qty\npen,1\nink,2\n");
    let page = sheet(&stage);
    page.invoke_select(1, 1);
    page.set_draft("9".into());
    // 上面多了一列：打到一半不重讀
    fs::write(&file, "name,qty\nnew,0\npen,1\nink,2\n").unwrap();
    follow(&stage.gui);
    stage.pump_for_a_moment();
    assert_eq!(cells(&stage).len(), 2);
    stage.gui.warn("an older reason");
    page.invoke_save();
    stage.wait("the refusal", |stage| !sheet(stage).get_problem().is_empty());
    assert_eq!(status(&stage.window), page.get_problem().as_str());
    stage.wait("the new rows", |stage| cells(stage).len() == 3);
    assert_eq!(fs::read_to_string(&file).unwrap(), "name,qty\nnew,0\npen,1\nink,2\n");
    // 跟著同一列往下，字還在；再存一次就寫進對的那一列
    assert_eq!((page.get_row(), page.get_draft().as_str(), page.get_original().as_str()), (2, "9", "2"));
    page.invoke_save();
    saved(&stage, &file, "name,qty\nnew,0\npen,1\nink,9\n");

    // 沒在打字時跟著檔案；選的那一列不見了就不選
    fs::write(&file, "name,qty\npen,1\n").unwrap();
    follow(&stage.gui);
    stage.wait("the shorter file", |stage| cells(stage).len() == 1);
    assert_eq!(page.get_row(), -1);
}

#[test]
fn rows_and_columns_are_added_and_removed() {
    let stage = Stage::new();
    let file = csv(&stage, "name,qty\npen,1\n");
    let page = sheet(&stage);
    let confirm = || {
        assert!(matches!(stage.gui.dialog.borrow().confirm(), Some(Confirm::Sheet(_))));
        stage.window.global::<Dialogs<'_>>().invoke_confirm_action();
    };
    page.invoke_start_adding();
    page.invoke_typed(0, "ink".into());
    page.invoke_insert();
    saved(&stage, &file, "name,qty\npen,1\nink,\n");
    assert_eq!((page.get_adding(), page.get_row()), (false, 1));
    page.invoke_select(0, 0);
    page.invoke_ask_remove_row();
    assert_eq!(fs::read_to_string(&file).unwrap(), "name,qty\npen,1\nink,\n");
    confirm();
    saved(&stage, &file, "name,qty\nink,\n");
    page.invoke_select(-2, 0);
    page.invoke_add_column();
    saved(&stage, &file, "name,New column,qty\nink,,\n");
    assert_eq!((page.get_row(), page.get_column()), (-2, 1));
    page.invoke_ask_remove_column();
    confirm();
    saved(&stage, &file, "name,qty\nink,\n");
}

#[test]
fn pages_sorting_and_the_source() {
    let stage = Stage::new();
    let rows: Vec<String> = (1..=450).map(|one| format!("{one},x{one}")).collect();
    let file = csv(&stage, &format!("n,name\n{}\n", rows.join("\n")));
    let page = sheet(&stage);
    let first = || cells(&stage)[0][0].clone();
    assert_eq!((cells(&stage).len(), page.get_can_back(), page.get_can_next()), (200, false, true));
    // 存檔還沒寫完就換頁
    page.invoke_select(0, 1);
    page.set_draft("first".into());
    page.invoke_turn(1);
    stage.wait("page 2", |_| first() == "201");
    stage.wait("the edit", |_| fs::read_to_string(&file).unwrap().starts_with("n,name\n1,first\n"));
    stage.pump_for_a_moment();
    assert_eq!((first().as_str(), page.get_problem().as_str(), page.get_row()), ("201", "", -1));
    // 檔案變了還在同一頁
    fs::write(&file, format!("n,name\n{}\n", rows[..210].join("\n"))).unwrap();
    follow(&stage.gui);
    stage.wait("the shorter page", |stage| cells(stage).len() == 10);
    page.invoke_sort(0);
    stage.wait("sorted", |_| first() == "1");
    page.invoke_sort(0);
    stage.wait("sorted down", |_| first() == "210");
    assert_eq!(page.get_columns().row_data(0).unwrap().sorted, 2);
    // 找到一半又多打字：晚回來的結果不能把字蓋掉
    page.set_find("x7".into());
    page.invoke_search("x7".into());
    page.set_find("x77".into());
    stage.wait("the first search", |stage| cells(stage).len() == 11);
    assert_eq!(page.get_find(), "x77");
    page.invoke_search("x77".into());
    stage.wait("the search", |stage| cells(stage).len() == 1);
    // 不存在的欄位：說明原因，畫面照舊
    request(&stage.gui, None, View { sort: Some("nope".to_owned()), ..View::default() });
    stage.wait("the reason", |stage| sheet(stage).get_problem().contains("nope"));
    assert_eq!(first(), "77");

    show_source(&stage.gui, true);
    assert!(stage.window.global::<Inspector<'_>>().get_view_source());
    // 移除 plugin：同一個檔案換成原始碼，裝回來又是表格
    let disable = |disabled: &[&str]| {
        let mut context = stage.gui.context.borrow().clone();
        context.config.plugins.disabled = disabled.iter().map(|one| (*one).to_owned()).collect();
        stage.gui.context.replace(context);
        features::apply(&stage.gui);
    };
    disable(&["csv"]);
    stage.wait("the source", |stage| sheet(stage).get_kind() == 0);
    assert_eq!(stage.window.global::<Inspector<'_>>().get_view_lines().row_count(), 211);
    disable(&[]);
    stage.wait("the table again", |stage| sheet(stage).get_kind() == 1);
}

#[test]
fn a_database_is_looked_through_and_edited() {
    let stage = Stage::new();
    let folder = stage.folder("shop");
    let file = folder.join("shop.db");
    let ask = |sql: &str| {
        // App 剛好在寫時等它放開
        let output = Command::new("sqlite3").args(["-cmd", ".timeout 10000"]).arg(&file).arg(sql).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    ask("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL, note TEXT);
         INSERT INTO items VALUES (1,'pen',NULL),(2,'ink','a'||char(10)||'b');
         CREATE TABLE other (x); CREATE VIEW names AS SELECT name FROM items;");
    open(&stage, &file);
    let page = sheet(&stage);
    let tables: Vec<String> = page.get_tables().iter().map(|one| one.to_string()).collect();
    assert_eq!(tables, ["items", "other", "names"]);
    assert_eq!(cells(&stage), [["1", "pen", "NULL"], ["2", "ink", "a⏎b"]]);
    page.invoke_select(1, 2);
    assert!(page.get_multiline());
    page.invoke_enter();
    page.invoke_set_null();
    stage.wait("null", |_| ask("SELECT count(*) FROM items WHERE note IS NULL") == "2\n");
    stage.pump_for_a_moment();
    // 沒改就按 Enter：不寫，也不會把上一次的復原蓋掉
    page.invoke_enter();
    stage.pump_for_a_moment();
    assert_eq!(ask("SELECT count(*) FROM items WHERE note IS NULL"), "2\n");
    page.invoke_undo();
    stage.wait("undone", |_| ask("SELECT count(*) FROM items WHERE note IS NULL") == "1\n");
    stage.pump_for_a_moment();
    // 資料庫不接受的：說原因，打的字還在
    page.invoke_select(0, 0);
    page.set_draft("2".into());
    page.invoke_save();
    stage.wait("the reason", |stage| !sheet(stage).get_problem().is_empty());
    stage.pump_for_a_moment();
    assert_eq!((page.get_row(), page.get_draft().as_str(), page.get_original().as_str()), (0, "2", "1"));
    // 不管它、直接換表：沒存進去的原因看得到，也不會說成那一列不見了
    page.invoke_pick_table(1);
    stage.wait("the other table", |stage| sheet(stage).get_table_index() == 1);
    stage.wait("why it was not saved", |stage| {
        format!("{}{}", said::text(&stage.window), sheet(stage).get_problem()).contains("UNIQUE")
    });
    assert_eq!((page.get_row(), page.get_can_undo()), (-1, false));
    assert_eq!(ask("SELECT group_concat(id) FROM items"), "1,2\n");
    page.invoke_pick_table(2);
    stage.wait("the view", |stage| cells(stage) == [["pen"], ["ink"]]);
    assert!(!page.get_editable());
    page.invoke_select(0, 0);
    assert!(!page.get_locked().is_empty());
    // 重讀還在同一張表
    reload_view(&stage.gui);
    stage.pump_for_a_moment();
    assert_eq!(page.get_table_index(), 2);
}
