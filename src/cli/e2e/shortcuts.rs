//! 快捷鍵：列出來與改。

use tempfile::TempDir;

use super::end_to_end::{json, run};

#[test]
fn the_shortcuts_are_listed_with_their_place() {
    let root = TempDir::new().unwrap();
    let rows = json(root.path(), &["shortcuts", "--json"]);
    let rows = rows.as_array().unwrap();
    let send = rows.iter().find(|one| one["place"] == "Message box" && one["keys"] == "Shift+Enter");
    assert!(send.is_some_and(|one| one["action"].as_str().unwrap().starts_with("Send")), "{rows:?}");
    assert!(run(root.path(), &["shortcuts"]).status.success());
}

#[test]
fn a_shortcut_is_changed_from_the_command_line() {
    let root = TempDir::new().unwrap();
    let keys = |id: &str| {
        let rows = json(root.path(), &["shortcuts", "--json"]);
        rows.as_array().unwrap().iter().find(|one| one["id"] == id).unwrap()["keys"].as_str().unwrap().to_owned()
    };
    assert_eq!(keys("find"), "Cmd+F");
    assert!(run(root.path(), &["shortcuts", "set", "find", "shift+cmd+j"]).status.success());
    assert_eq!(keys("find"), "Shift+Cmd+J");
    // 被用著、編輯文字用的、不存在的動作都不收；`config set` 走同一條路
    for refused in [
        ["shortcuts", "set", "quit", "Shift+Cmd+J"],
        ["shortcuts", "set", "quit", "Cmd+C"],
        ["shortcuts", "set", "nothing", "Cmd+J"],
        ["config", "set", "shortcuts.quit", "Shift+Cmd+J"],
    ] {
        assert!(!run(root.path(), &refused).status.success(), "{refused:?}");
    }
    assert!(run(root.path(), &["config", "set", "shortcuts.quit", "Cmd+J"]).status.success());
    assert!(run(root.path(), &["shortcuts", "clear", "save"]).status.success());
    assert_eq!((keys("quit").as_str(), keys("save").as_str()), ("Cmd+J", ""));
    assert!(run(root.path(), &["shortcuts", "reset", "quit"]).status.success());
    assert_eq!((keys("quit").as_str(), keys("find").as_str()), ("Cmd+Q", "Shift+Cmd+J"));
    assert!(run(root.path(), &["shortcuts", "reset", "--all"]).status.success());
    assert_eq!((keys("find").as_str(), keys("save").as_str()), ("Cmd+F", "Cmd+S"));
}
