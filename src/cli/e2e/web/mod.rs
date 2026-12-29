//! 書籤與網頁的端到端測試。

use std::fs;

use tempfile::TempDir;

use super::end_to_end::{json, run};

#[test]
fn bookmarks_are_inherited_and_moved() {
    let root = TempDir::new().unwrap();
    let inside = root.path().join("shop/web");
    fs::create_dir_all(&inside).unwrap();
    let (shop, web) = (inside.parent().unwrap().to_str().unwrap(), inside.to_str().unwrap());
    let added = json(root.path(), &["bookmark", "add", "wiki.example.com", "--title", "Wiki", "--dir", shop, "--json"]);
    assert_eq!((&added["address"], &added["title"]), (&"https://wiki.example.com".into(), &"Wiki".into()));
    let id = added["id"].as_str().unwrap();
    let count = |dir: &str| json(root.path(), &["bookmark", "list", "--dir", dir, "--json"]).as_array().unwrap().len();
    assert_eq!((count(shop), count(web)), (1, 1));
    assert!(run(root.path(), &["bookmark", "move", id, web]).status.success());
    assert_eq!((count(shop), count(web)), (0, 1));
    let changed = json(root.path(), &["bookmark", "edit", id, "--address", "localhost:5173", "--json"]);
    assert_eq!((&changed["address"], &changed["title"]), (&"http://localhost:5173".into(), &"Wiki".into()));
    assert_eq!(run(root.path(), &["bookmark", "add", "nonsense", "--dir", web]).status.code(), Some(3));
    assert!(run(root.path(), &["bookmark", "rm", id]).status.success());
    assert_eq!(json(root.path(), &["bookmark", "list", "--all", "--json"]).as_array().unwrap().len(), 0);
}

#[test]
fn the_window_is_needed_and_removed_plugins_refuse() {
    let root = TempDir::new().unwrap();
    let refused = |arguments: &[&str], reason: &str| {
        let output = run(root.path(), arguments);
        let told = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(3), "{arguments:?}: {told}");
        assert!(told.contains(reason), "{arguments:?}: {told}");
    };
    // 命令列自己不讀 cookie：視窗沒開就什麼都不做
    refused(&["cookies", "import", "github.com"], "window is not open");
    refused(&["cookies", "import", "nonsense"], "not a web address");
    refused(&["web", "open", "example.com"], "window is not open");
    refused(&["web", "open", "file:///etc/hosts"], "not a web address");
    // 匯入靠網頁 plugin：移除網頁，匯入也停用
    assert!(run(root.path(), &["extension", "disable", "webview"]).status.success());
    refused(&["web", "show"], "webview");
    refused(&["cookies", "import"], "safari-cookies");
}

#[test]
fn terminals_need_the_window() {
    let root = TempDir::new().unwrap();
    let refused = |arguments: &[&str], reason: &str| {
        let output = run(root.path(), arguments);
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.code() == Some(3) && error.contains(reason), "{arguments:?}: {error}");
    };
    assert_eq!(run(root.path(), &["shell", "list"]).stdout, b"");
    refused(&["shell", "new"], "window is not open");
    refused(&["shell", "show", "nope"], "No terminal nope");
    refused(&["shell", "close", "nope"], "No terminal nope");
    let missing = run(root.path(), &["shell", "new", "--dir", "missing"]);
    assert!(!missing.status.success() && String::from_utf8_lossy(&missing.stderr).contains("missing"));
}
