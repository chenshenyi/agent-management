use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;

use rusqlite::Connection;

use super::{add, is_database, read, remove, set, tables};
use crate::{Cell, Grid, PAGE, View};

fn database(sql: &str) -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("data");
    Connection::open(&file).unwrap().execute_batch(sql).unwrap();
    (folder, file)
}

fn all() -> View {
    View { limit: PAGE, ..View::default() }
}

fn keys(grid: &Grid) -> Vec<&str> {
    grid.rows.iter().map(|row| row.key.as_str()).collect()
}

fn number(text: &str) -> Cell {
    Cell::Number(text.to_owned())
}

fn word(text: &str) -> Cell {
    Cell::Text(text.to_owned())
}

#[test]
fn tables_come_first_and_views_can_only_be_read() {
    let (_folder, file) = database(
        "CREATE TABLE \"we\"\"ird\" (a); CREATE TABLE b (id INTEGER PRIMARY KEY, x); INSERT INTO b VALUES (1, 'q');
         CREATE VIEW a AS SELECT x FROM b;",
    );
    assert!(is_database(&file) && !is_database(file.parent().unwrap()));
    let found = tables(&file).unwrap();
    assert_eq!(
        found.iter().map(|one| (one.name.as_str(), one.view)).collect::<Vec<_>>(),
        [("b", false), ("we\"ird", false), ("a", true)]
    );
    assert!(!read(&file, "a", &all()).unwrap().editable);
    assert!(add(&file, "a", &[]).unwrap_err().to_string().contains("only be viewed"));
    assert!(add(&file, "we\"ird", &[]).is_ok());
    assert!(read(&file, "nope", &all()).unwrap_err().to_string().contains("no table"));
}

#[test]
fn values_keep_their_types() {
    let (_folder, file) = database(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER, r REAL, s TEXT, any, b BLOB, twice AS (n * 2));
         INSERT INTO t VALUES (7, 1, 2, '', 5, x'0102');",
    );
    let grid = read(&file, "t", &all()).unwrap();
    assert_eq!(
        grid.rows[0].cells,
        [number("7"), number("1"), number("2.0"), word(""), number("5"), Cell::Blob(2), number("2")]
    );
    set(&file, "t", "7", "n", Some("12"), Some(&number("1"))).unwrap();
    set(&file, "t", "7", "s", Some("34"), Some(&word(""))).unwrap();
    set(&file, "t", "7", "any", Some("6"), None).unwrap();
    set(&file, "t", "7", "r", None, None).unwrap();
    let cells = read(&file, "t", &all()).unwrap().rows.remove(0).cells;
    assert_eq!(cells[1..5], [number("12"), Cell::Null, word("34"), number("6")]);
    assert!(set(&file, "t", "7", "twice", Some("1"), None).unwrap_err().to_string().contains("computed"));
    // 畫面上的舊值不對了、那一列不在了
    assert!(
        set(&file, "t", "7", "n", Some("9"), Some(&number("1"))).unwrap_err().to_string().contains("something else")
    );
    assert!(set(&file, "t", "8", "n", Some("9"), None).unwrap_err().to_string().contains("no row 8"));
}

#[test]
fn rows_are_told_apart_with_any_kind_of_key() {
    let (_folder, file) = database(
        "CREATE TABLE pair (a TEXT, b INTEGER, v, PRIMARY KEY (b, a)) WITHOUT ROWID;
         INSERT INTO pair VALUES ('x', 1, 'one'), ('y', 1, 'two');
         CREATE TABLE plain (rowid, v); INSERT INTO plain VALUES ('same', 1), ('same', 2);
         CREATE TABLE loose (k TEXT PRIMARY KEY, v); INSERT INTO loose VALUES (NULL, 1), (NULL, 2), ('k', 3);",
    );
    assert_eq!(keys(&read(&file, "pair", &all()).unwrap()), ["[1,\"x\"]", "[1,\"y\"]"]);
    remove(&file, "pair", "[1,\"x\"]").unwrap();
    assert_eq!(keys(&read(&file, "pair", &all()).unwrap()), ["[1,\"y\"]"]);
    assert_eq!(keys(&read(&file, "plain", &all()).unwrap()), ["1", "2"]);
    remove(&file, "plain", "2").unwrap();
    assert_eq!(read(&file, "plain", &all()).unwrap().rows[0].cells[1], number("1"));
    // 主鍵是 NULL 的有兩列：分不出來就都不動
    assert!(remove(&file, "loose", "null").is_err());
    assert!(set(&file, "loose", "null", "v", Some("9"), None).is_err());
    assert_eq!(read(&file, "loose", &all()).unwrap().total, 3);
    set(&file, "loose", "k", "v", Some("4"), None).unwrap();
}

#[test]
fn rows_are_added_and_the_rules_of_the_database_hold() {
    let (_folder, file) = database(
        "CREATE TABLE p (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
         CREATE TABLE c (id INTEGER PRIMARY KEY, p INTEGER REFERENCES p(id));",
    );
    let named = |name: &str, value: Option<&str>| [(name.to_owned(), value.map(str::to_owned))];
    assert_eq!(add(&file, "p", &named("name", Some("a"))).unwrap(), "1");
    assert_eq!(add(&file, "c", &named("p", Some("1"))).unwrap(), "1");
    assert!(add(&file, "p", &[]).unwrap_err().to_string().contains("NOT NULL"));
    assert!(add(&file, "p", &named("nope", None)).unwrap_err().to_string().contains("no column nope"));
    assert!(remove(&file, "p", "1").unwrap_err().to_string().contains("FOREIGN KEY"));
    remove(&file, "c", "1").unwrap();
    remove(&file, "p", "1").unwrap();
}

#[test]
fn large_tables_are_found_sorted_and_paged() {
    let (_folder, file) = database(
        "PRAGMA journal_mode = WAL; CREATE TABLE t (id INTEGER PRIMARY KEY, s TEXT);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000)
         INSERT INTO t SELECT i, 'Item_' || (i % 10) FROM n;",
    );
    let view = View { offset: 200, limit: 2, ..View::default() };
    let page = read(&file, "t", &view).unwrap();
    assert_eq!((keys(&page), page.total), (vec!["201", "202"], 1000));
    let view = View { find: "item_3".to_owned(), sort: Some("id".to_owned()), descending: true, ..view };
    let beyond = read(&file, "t", &view).unwrap();
    assert_eq!((keys(&beyond), beyond.total), (Vec::new(), 100));
    let first = read(&file, "t", &View { offset: 0, ..view.clone() }).unwrap();
    assert_eq!(keys(&first), ["993", "983"]);
    assert!(read(&file, "t", &View { sort: Some("nope".to_owned()), ..view }).is_err());
}

#[test]
fn a_locked_database_is_refused_not_waited_for_forever() {
    let (_folder, file) = database("CREATE TABLE t (a); INSERT INTO t VALUES (1);");
    let other = Connection::open(&file).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(set(&file, "t", "1", "a", Some("2"), None).unwrap_err().to_string().contains("Another program"));
    assert_eq!(read(&file, "t", &all()).unwrap().total, 1);
}

#[test]
fn very_long_values_are_cut_and_not_edited() {
    let (_folder, file) =
        database("CREATE TABLE t (a); INSERT INTO t VALUES (replace(hex(zeroblob(50000)), '0', '字'));");
    let cell = read(&file, "t", &all()).unwrap().rows.remove(0).cells.remove(0);
    assert!(!cell.editable() && cell.value().unwrap().chars().all(|one| one == '字'));
}

#[test]
fn looking_at_a_wal_database_leaves_nothing_beside_it() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("50% #1?.db");
    let writer = Connection::open(&file).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL; CREATE TABLE t (id INTEGER PRIMARY KEY, x); INSERT INTO t VALUES (1, 'a');",
        )
        .unwrap();
    // 別的程式開著時，還在 -wal 裡的內容也看得到
    assert_eq!(keys(&read(&file, "t", &all()).unwrap()), ["1"]);
    drop(writer);
    let beside = || fs::read_dir(folder.path()).unwrap().count();
    assert_eq!(beside(), 1);
    assert_eq!(keys(&read(&file, "t", &all()).unwrap()), ["1"]);
    assert_eq!(beside(), 1);
    let mode = |mode| fs::set_permissions(folder.path(), Permissions::from_mode(mode)).unwrap();
    mode(0o555);
    let found = read(&file, "t", &all());
    mode(0o755);
    assert_eq!(keys(&found.unwrap()), ["1"]);
}
