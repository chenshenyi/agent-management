use std::fs;
use std::path::PathBuf;

use super::{Edit, edit, read};
use crate::{Cell, PAGE, View};

fn sheet(name: &str, text: &str) -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join(name);
    fs::write(&file, text).unwrap();
    (folder, file)
}

fn all() -> View {
    View { limit: PAGE, ..View::default() }
}

fn texts(grid: &crate::Grid) -> Vec<Vec<&str>> {
    grid.rows.iter().map(|row| row.cells.iter().map(|one| one.value().unwrap()).collect()).collect()
}

fn set(row: usize, column: usize, value: &str) -> Edit {
    Edit::Set { row, column, value: value.to_owned() }
}

#[test]
fn quotes_newlines_and_short_rows_are_read() {
    let (_folder, file) =
        sheet("a.csv", "\u{feff}name;note\r\n\"a;b\";\"one\r\ntwo \"\"x\"\"\"\r\n\r\nshort\r\n5\" pipe;x");
    let grid = read(&file, &all()).unwrap();
    assert_eq!(grid.columns.iter().map(|one| one.name.as_str()).collect::<Vec<_>>(), ["name", "note"]);
    assert_eq!(texts(&grid), [["a;b", "one\r\ntwo \"x\""], ["short", ""], ["5\" pipe", "x"]]);
    assert_eq!(grid.rows[1].key, "2");
}

#[test]
fn an_edit_changes_only_its_own_bytes() {
    let before = "\u{feff}id;name;note\r\n1;\"a\";\"x\r\ny\"\r\n2;b\r\n3;c;z";
    for (change, after) in [
        (set(1, 1, "q\"r"), "\u{feff}id;name;note\r\n1;\"q\"\"r\";\"x\r\ny\"\r\n2;b\r\n3;c;z"),
        (set(2, 2, "new;"), "\u{feff}id;name;note\r\n1;\"a\";\"x\r\ny\"\r\n2;b;\"new;\"\r\n3;c;z"),
        (set(0, 0, "key"), "\u{feff}key;name;note\r\n1;\"a\";\"x\r\ny\"\r\n2;b\r\n3;c;z"),
        (
            Edit::AddRow { after: Some(3), values: vec!["4".to_owned()] },
            "\u{feff}id;name;note\r\n1;\"a\";\"x\r\ny\"\r\n2;b\r\n3;c;z\r\n4;;",
        ),
        (Edit::RemoveRow(3), "\u{feff}id;name;note\r\n1;\"a\";\"x\r\ny\"\r\n2;b"),
        (Edit::RemoveRow(1), "\u{feff}id;name;note\r\n2;b\r\n3;c;z"),
        (
            Edit::AddColumn { after: 1, name: "n".to_owned() },
            "\u{feff}id;name;n;note\r\n1;\"a\";;\"x\r\ny\"\r\n2;b;\r\n3;c;;z",
        ),
        (Edit::RemoveColumn(0), "\u{feff}name;note\r\n\"a\";\"x\r\ny\"\r\nb\r\nc;z"),
        (Edit::RemoveColumn(2), "\u{feff}id;name\r\n1;\"a\"\r\n2;b\r\n3;c"),
    ] {
        let (_folder, file) = sheet("a.csv", before);
        edit(&file, &change, None).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), after, "{change:?}");
    }
}

#[test]
fn one_column_can_be_emptied_and_an_empty_file_filled() {
    let (_folder, file) = sheet("a.tsv", "only\nx\n");
    edit(&file, &set(1, 0, ""), None).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "only\n\"\"\n");
    assert_eq!(read(&file, &all()).unwrap().rows[0].cells, [Cell::Text(String::new())]);
    let (_other, empty) = sheet("b.csv", "");
    edit(&empty, &Edit::AddRow { after: None, values: vec!["id".to_owned()] }, None).unwrap();
    assert_eq!(fs::read_to_string(&empty).unwrap(), "id");
}

#[test]
fn a_file_changed_elsewhere_or_a_missing_place_is_refused() {
    let (_folder, file) = sheet("a.csv", "a,b\n1,2\n");
    let seen = read(&file, &all()).unwrap().version;
    edit(&file, &set(1, 0, "9"), Some(seen)).unwrap();
    assert!(edit(&file, &set(1, 0, "8"), Some(seen)).unwrap_err().to_string().contains("changed by something else"));
    assert!(edit(&file, &set(5, 0, "8"), None).unwrap_err().to_string().contains("row 5"));
    assert!(edit(&file, &set(1, 2, "8"), None).unwrap_err().to_string().contains("column 3"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "a,b\n9,2\n");
    fs::write(&file, b"a\n\xa4\xa4\n").unwrap();
    assert!(read(&file, &all()).unwrap_err().to_string().contains("UTF-8"));
}

#[test]
fn rows_are_found_sorted_and_paged() {
    let (_folder, file) = sheet("a.csv", "n,word\n10,Bee\n9,ant\nx,bean\n100,cat\n");
    let view = |find: &str, sort: &str, descending, offset, limit| View {
        find: find.to_owned(),
        sort: (!sort.is_empty()).then(|| sort.to_owned()),
        descending,
        offset,
        limit,
    };
    let keys = |wanted: &View| {
        let grid = read(&file, wanted).unwrap();
        (grid.rows.iter().map(|row| row.key.clone()).collect::<Vec<_>>().join(" "), grid.total)
    };
    assert_eq!(keys(&view("BE", "", false, 0, 9)), ("1 3".to_owned(), 2));
    assert_eq!(keys(&view("", "n", false, 0, 9)), ("2 1 4 3".to_owned(), 4));
    assert_eq!(keys(&view("", "2", true, 1, 2)), ("1 3".to_owned(), 4));
    assert!(read(&file, &view("", "zzz", false, 0, 9)).is_err());
}
