//! 待處理總覽與靜音的端到端測試。

mod review;

use std::fs;
use std::thread;
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;

use super::end_to_end::{json, run};

#[test]
fn a_finished_session_waits_until_it_is_seen() {
    let root = TempDir::new().unwrap();
    let call = |arguments: &[&str]| {
        let output = run(root.path(), arguments);
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
    };
    assert_eq!(json(root.path(), &["waiting", "--json"]), Value::Array(Vec::new()));
    call(&["new", "--dir", root.path().to_str().unwrap(), "--title", "tests"]);
    let all = json(root.path(), &["list", "--json"]);
    let id = all[0]["id"].as_str().unwrap();
    let state = root.path().join("state/agent-management/sessions").join(id);
    fs::create_dir_all(&state).unwrap();
    // 時間要跟第一次查的記號分得開
    thread::sleep(Duration::from_millis(10));
    fs::write(state.join("exit.json"), r#"{"code": 1}"#).unwrap();

    let found = json(root.path(), &["waiting", "--json"]);
    assert_eq!(
        (&found[0]["kind"], &found[0]["seen"], &found[0]["muted"]),
        (&"failed".into(), &false.into(), &false.into())
    );
    call(&["mute", id]);
    assert_eq!(json(root.path(), &["waiting", "--json"])[0]["muted"], true);
    call(&["mute", id, "--off"]);
    thread::sleep(Duration::from_millis(10));
    call(&["waiting", "--seen", id]);
    let after = json(root.path(), &["waiting", "--json"]);
    assert_eq!((&after[0]["seen"], &after[0]["muted"]), (&true.into(), &false.into()));

    // 移除 plugin 之後命令跟著拒絕
    call(&["extension", "disable", "attention"]);
    assert_eq!(run(root.path(), &["waiting"]).status.code(), Some(3));
}
