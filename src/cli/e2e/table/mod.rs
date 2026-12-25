//! `csv` 與 `db` 的端到端測試。

use std::fs;
use std::process::Command;

use serde_json::json as value;
use tempfile::TempDir;

use super::end_to_end::{json, run};

#[test]
fn a_csv_file_is_shown_and_edited() {
    let root = TempDir::new().unwrap();
    let path = root.path().join("list.csv");
    fs::write(&path, "name,qty\npen,1\nink,20\n").unwrap();
    let file = path.to_str().unwrap();
    let edit = |arguments: &[&str], wanted: &str| {
        let output = run(root.path(), &[&["csv"], arguments].concat());
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), wanted, "{arguments:?}");
    };
    let shown = json(root.path(), &["csv", "show", file, "--sort", "qty", "--desc", "--json"]);
    assert_eq!(shown["rows"][0], value!({ "row": "2", "cells": ["ink", "20"] }));
    assert_eq!(json(root.path(), &["csv", "show", file, "--find", "PEN", "--json"])["total"], 1);
    edit(&["set", file, "1", "qty", "-5"], "name,qty\npen,-5\nink,20\n");
    edit(&["set", file, "0", "2", "count"], "name,count\npen,-5\nink,20\n");
    edit(&["add-row", file, "nib", "--after", "1"], "name,count\npen,-5\nnib,\nink,20\n");
    edit(&["remove-row", file, "1"], "name,count\nnib,\nink,20\n");
    edit(&["add-column", file, "note", "--after", "name"], "name,note,count\nnib,,\nink,,20\n");
    edit(&["remove-column", file, "note"], "name,count\nnib,\nink,20\n");
    assert_eq!(run(root.path(), &["csv", "set", file, "9", "count", "1"]).status.code(), Some(3));
}

#[test]
fn a_database_is_shown_and_edited() {
    let root = TempDir::new().unwrap();
    let path = root.path().join("shop.db");
    let file = path.to_str().unwrap();
    let sql = "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT DEFAULT 'new', note);
               INSERT INTO items VALUES (1,'pen',x'0102');";
    assert!(Command::new("sqlite3").args([file, sql]).status().unwrap().success());
    let done = |arguments: &[&str]| {
        let output = run(root.path(), &[&["db"], arguments].concat());
        assert!(output.status.success(), "{arguments:?}: {output:?}");
    };
    let rows = || json(root.path(), &["db", "show", file, "items", "--json"])["rows"].clone();
    assert_eq!(json(root.path(), &["db", "tables", file, "--json"]), value!([{ "name": "items", "view": false }]));
    assert_eq!(rows()[0]["cells"], value!([1, "pen", { "bytes": 2 }]));
    done(&["set", file, "items", "1", "name", "blue pen"]);
    done(&["set", file, "items", "1", "note", "--null"]);
    done(&["add-row", file, "items", "note=a=b"]);
    assert_eq!(rows()[0]["cells"], value!([1, "blue pen", null]));
    assert_eq!(rows()[1], value!({ "row": "2", "cells": [2, "new", "a=b"] }));
    done(&["remove-row", file, "items", "1"]);
    assert_eq!(rows().as_array().unwrap().len(), 1);
    assert_eq!(run(root.path(), &["db", "remove-row", file, "items", "1"]).status.code(), Some(3));
}
