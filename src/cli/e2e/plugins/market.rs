//! 市集搬家的端到端測試。

use std::fs;

use tempfile::TempDir;

use super::scan::{commit, market};
use crate::end_to_end::{json, run};

#[test]
fn a_moved_marketplace_can_be_pointed_at_its_new_place() {
    let root = TempDir::new().unwrap();
    let (old, new, other) = (root.path().join("old"), root.path().join("new"), root.path().join("other"));
    market(&old);
    let call = |arguments: &[&str]| {
        let output = run(root.path(), arguments);
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
    };
    let refused = |arguments: &[&str]| {
        let output = run(root.path(), arguments);
        assert!(!output.status.success(), "{arguments:?}");
        String::from_utf8(output.stderr).unwrap()
    };
    let list = || json(root.path(), &["extension", "marketplace", "list", "--json"]);
    call(&["extension", "marketplace", "add", old.to_str().unwrap()]);
    call(&["extension", "install", "lang-a@m", "--yes"]);
    assert_eq!(list()[0]["gone"], false);
    fs::rename(&old, &new).unwrap();
    assert_eq!(list()[0]["gone"], true);
    // 說得出原本在哪、該怎麼做，不是 git 的錯誤
    let problem = refused(&["extension", "marketplace", "update", "m"]);
    assert!(problem.contains(old.to_str().unwrap()) && problem.contains("marketplace move m"), "{problem}");
    // 別的市集、不存在的位置都不收，原本的清單還在
    market(&other);
    let catalog = other.join(".agent-management/marketplace.json");
    let renamed = fs::read_to_string(&catalog).unwrap().replacen(r#""name":"m""#, r#""name":"x""#, 1);
    fs::write(&catalog, renamed).unwrap();
    commit(&other);
    assert!(
        refused(&["extension", "marketplace", "move", "m", other.to_str().unwrap()]).contains("another marketplace, x")
    );
    refused(&["extension", "marketplace", "move", "m", root.path().join("nowhere").to_str().unwrap()]);
    assert_eq!((list()[0]["url"].as_str(), list()[0]["plugins"].as_array().unwrap().len()), (old.to_str(), 6));
    call(&["extension", "marketplace", "move", "m", new.to_str().unwrap()]);
    assert_eq!((list()[0]["url"].as_str(), &list()[0]["gone"]), (new.to_str(), &false.into()));
    call(&["extension", "marketplace", "update", "m"]);
    // 裝好的沒動
    call(&["extension", "uninstall", "lang-a"]);
}
