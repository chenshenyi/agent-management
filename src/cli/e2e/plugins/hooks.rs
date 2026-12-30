//! extension 接進主程式的子命令：直接放一個「裝好的」腳本（完全信任、不進沙箱），看命令列交給它什麼。

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use tempfile::TempDir;

use super::scan::write;
use crate::end_to_end::{json, run};

/// 把請求記下來；參數裡有 `broken` 就回報失敗
const NOTE: &str = r#"#!/bin/sh
read -r request
echo "$request" > "$PWD/request"
case "$request" in
*broken*) echo '{"error":"it is broken"}' ;;
*) echo '{"lines":["kept"],"output":{"count":1}}' ;;
esac
"#;

fn installed(root: &Path) {
    let home = root.join("data/agent-management/plugins/installed/note");
    let manifest = r#"{"protocol":6,"name":"note","title":"x","bin":"note","level":"full","contributes":["tab"],"commands":["note"]}"#;
    let record = format!(r#"{{"manifest":{manifest},"marketplace":"m","url":"u","commit":"c"}}"#);
    write(&home.join("install.json"), &record);
    write(&home.join("bin/note"), NOTE);
    fs::set_permissions(home.join("bin/note"), Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn an_extension_adds_a_command() {
    let root = TempDir::new().unwrap();
    installed(root.path());
    let inside = root.path().join("inside");
    fs::create_dir_all(&inside).unwrap();
    let here = inside.to_str().unwrap();

    let printed = json(root.path(), &["note", "add", "--title", "two words", "--dir", here, "--json"]);
    assert_eq!(printed["count"], 1);
    let request = fs::read_to_string(root.path().join("data/agent-management/plugins/data/note/request")).unwrap();
    let request: serde_json::Value = serde_json::from_str(&request).unwrap();
    assert_eq!(request["method"], "command");
    assert_eq!(request["args"], serde_json::json!(["note", "add", "--title", "two words"]));
    assert!(request["directory"].as_str().unwrap().ends_with("inside"), "{request}");

    let failed = run(root.path(), &["note", "broken"]);
    assert!(!failed.status.success() && String::from_utf8_lossy(&failed.stderr).contains("it is broken"));
    let unknown = run(root.path(), &["nothing"]);
    assert!(!unknown.status.success() && String::from_utf8_lossy(&unknown.stderr).contains("No command nothing"));
    assert!(run(root.path(), &["extension", "disable", "note"]).status.success());
    assert!(!run(root.path(), &["note", "add"]).status.success());
}
