//! `--refer` 的端到端測試：用假的 claude 看送出去的內容。

use std::fs;
use std::path::Path;

use tempfile::TempDir;

use super::talk::{prepare, until};
use crate::end_to_end::{json, run};

/// 假的 claude 收到的訊息
fn received(root: &Path, id: &str, wanted: &str) {
    let log = root.join("claude/projects/x").join(format!("{id}.jsonl"));
    until(wanted, || fs::read_to_string(&log).is_ok_and(|text| text.contains(wanted)));
}

#[test]
fn references_are_written_into_the_message() {
    let root = TempDir::new().unwrap();
    let id = prepare(root.path());
    let work = root.path().join("work");
    let folder = work.to_str().unwrap();
    let sessions = || json(root.path(), &["list", "--json"]).as_array().unwrap().len();

    let missing = run(root.path(), &["new", "--dir", folder, "--refer", "file:nope"]);
    assert!(!missing.status.success() && String::from_utf8_lossy(&missing.stderr).contains("nope"));
    assert_eq!(sessions(), 1, "no session is made when a reference cannot be read");

    // 只有引用、沒有任務
    let sent = run(root.path(), &["send", &id, "--refer", "file:a.txt"]);
    assert!(sent.status.success(), "{}", String::from_utf8_lossy(&sent.stderr));
    received(root.path(), &id, "Referenced file");

    let made = json(root.path(), &["new", "--dir", folder, "--refer", "file:a.txt", "--json"]);
    let new = made["id"].as_str().unwrap();
    received(root.path(), new, "Referenced file");
    assert_eq!(json(root.path(), &["show", new, "--json"])["title"], "a.txt");
}
