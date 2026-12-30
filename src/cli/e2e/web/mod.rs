//! 網頁的端到端測試。

use tempfile::TempDir;

use super::end_to_end::run;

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
