//! 快速跳轉與搜尋對話的端到端測試。

use std::fs;

use serde_json::{Value, json as value};
use tempfile::TempDir;

use super::end_to_end::{json, run};

#[test]
fn names_and_files_are_found_by_any_word() {
    let root = TempDir::new().unwrap();
    let work = root.path().join("shop");
    fs::create_dir_all(work.join("src")).unwrap();
    fs::write(work.join("src/cart.rs"), "").unwrap();
    fs::write(work.join("notes.md"), "").unwrap();
    let dir = work.to_str().unwrap();
    assert!(run(root.path(), &["root", "add", dir]).status.success());
    assert!(run(root.path(), &["new", "--dir", dir, "--title", "Fix the cart"]).status.success());

    let found = json(root.path(), &["jump", "cart", "--json"]);
    assert_eq!((&found[0]["kind"], &found[0]["title"]), (&"session".into(), &"Fix the cart".into()));
    let id = json(root.path(), &["list", "--json"])[0]["id"].clone();
    assert_eq!(found[0]["target"], id);
    assert_eq!(json(root.path(), &["jump", "no-such-name", "--json"]), Value::Array(Vec::new()));

    let files = |query: &str| json(root.path(), &["jump", query, "--files", "--dir", dir, "--json"]);
    assert_eq!(files("CART"), value!(["src/cart.rs"]));
    assert_eq!(files("src/c"), value!(["src/cart.rs"]));

    assert!(run(root.path(), &["extension", "disable", "jump"]).status.success());
    assert_eq!(run(root.path(), &["jump"]).status.code(), Some(3));
}

#[test]
fn what_was_said_is_found_with_its_turn() {
    let root = TempDir::new().unwrap();
    let folder = root.path().join("claude/projects/x");
    fs::create_dir_all(&folder).unwrap();
    let id = "0b7e3c52-6a0f-4b0e-9d5e-2f6f7a1c9d10";
    let user = |text: &str| value!({ "type": "user", "cwd": "/w", "message": { "content": text } }).to_string();
    let reply =
        value!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Use a Mutex here" }] } });
    let log = [user("hello"), user("which lock?"), reply.to_string(), String::new()].join("\n");
    fs::write(folder.join(format!("{id}.jsonl")), &log).unwrap();

    let found = json(root.path(), &["chats", "mutex", "--json"]);
    let chat = &found["chats"][0];
    assert_eq!((&chat["id"], &chat["turn"], &chat["who"]), (&id.into(), &2.into(), &"agent".into()));
    assert_eq!((&chat["found"], &found["truncated"]), (&"Mutex".into(), &false.into()));
    // 只讀：紀錄一個字都沒動
    assert_eq!(fs::read_to_string(folder.join(format!("{id}.jsonl"))).unwrap(), log);
}

/// `/model` 這類在背景執行時沒有用的指令：送出前就拒絕，不留下空的 session
#[test]
fn a_command_without_effect_starts_nothing() {
    let root = TempDir::new().unwrap();
    let directory = root.path().to_str().unwrap();
    let output = run(root.path(), &["new", "--dir", directory, "/model opus"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("/model has no effect here"));
    assert_eq!(json(root.path(), &["list", "--json"]).as_array().unwrap().len(), 0);
}
