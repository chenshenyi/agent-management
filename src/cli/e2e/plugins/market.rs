//! 市集搬家的端到端測試。

use std::fs;
use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

use super::scan::{commit, market, write};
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

/// 一個語言 plugin 的市集；`related` 是旁邊的 repo
fn small(repository: &Path, name: &str, plugins: &[&str], related: &str) {
    let mut entries = Vec::new();
    for plugin in plugins {
        entries.push(format!(r#"{{"name":"{plugin}","source":"{plugin}","category":"language"}}"#));
        let manifest = format!(
            r#"{{"protocol":2,"name":"{plugin}","title":"x","level":"data","language":"language.toml","contributes":["language"]}}"#
        );
        write(&repository.join(plugin).join("plugin.json"), &manifest);
        write(&repository.join(plugin).join("language.toml"), "extensions = [\"aa\"]\n");
    }
    let list = format!(r#"{{"name":"{name}","related":[{related}],"plugins":[{}]}}"#, entries.join(","));
    write(&repository.join(".agent-management/marketplace.json"), &list);
    commit(repository);
}

#[test]
fn a_marketplace_split_into_several_repos_stays_one_for_the_user() {
    let root = TempDir::new().unwrap();
    let place = root.path().join("here");
    let (main, side) = (place.join("main"), place.join("side"));
    small(&main, "am-plugins", &["lang-a", "lang-b"], "");
    let call = |arguments: &[&str]| {
        let output = run(root.path(), arguments);
        (output.status.success(), String::from_utf8_lossy(&output.stderr).into_owned())
    };
    let works = |arguments: &[&str]| assert_eq!(call(arguments), (true, String::new()), "{arguments:?}");
    let names = || -> Vec<(String, String)> {
        let all = json(root.path(), &["extension", "marketplace", "list", "--json"]);
        let text = |one: &Value, key: &str| one[key].as_str().unwrap().to_owned();
        all.as_array().unwrap().iter().map(|one| (text(one, "name"), text(one, "url"))).collect()
    };
    let at = |path: &Path| path.to_str().unwrap().to_owned();
    works(&["extension", "marketplace", "add", &at(&main)]);
    works(&["extension", "install", "lang-a@am-plugins", "--yes"]);
    // 語言搬到旁邊的 repo：更新主市集就跟著加入，裝好的改記新的位置
    small(&side, "am-side", &["lang-a"], "");
    small(&main, "am-plugins", &["lang-b"], r#""side""#);
    // 使用者先自己加了旁邊的，之後照樣歸到主市集
    works(&["extension", "marketplace", "add", &at(&side)]);
    works(&["extension", "marketplace", "update", "am-plugins"]);
    assert_eq!(names(), [("am-plugins".to_owned(), at(&main)), ("am-side".to_owned(), at(&side))]);
    let record = root.path().join("data/agent-management/plugins/installed/lang-a/install.json");
    let read = || serde_json::from_str::<Value>(&fs::read_to_string(&record).unwrap()).unwrap();
    assert_eq!((read()["marketplace"].as_str(), read()["url"].as_str()), (Some("am-side"), side.to_str()));
    works(&["extension", "install", "lang-a@am-side", "--yes"]);
    // 跟著來的不能單獨移除
    let (removed, problem) = call(&["extension", "marketplace", "remove", "am-side"]);
    assert!(!removed && problem.contains("comes with the marketplace am-plugins"), "{problem}");
    // 整個資料夾搬家：指到新的主市集，旁邊的跟著換
    let moved = root.path().join("there");
    fs::rename(&place, &moved).unwrap();
    works(&["extension", "marketplace", "move", "am-plugins", &at(&moved.join("main"))]);
    assert_eq!(names()[1], ("am-side".to_owned(), at(&moved.join("side"))));
    // 旁邊的抓不到：說得出是哪一個，原本的還在
    fs::rename(moved.join("side"), root.path().join("away")).unwrap();
    let (updated, reason) = call(&["extension", "marketplace", "update", "am-plugins"]);
    assert!(!updated && reason.contains("side: "), "{reason}");
    assert_eq!(names().len(), 2);
    // 移除主市集時一起走，裝好的不動
    works(&["extension", "marketplace", "remove", "am-plugins"]);
    assert!(names().is_empty() && record.exists());
}

/// 功能從內建搬到市集之後：以前取代它的照樣能解除安裝，以前移除過它的人裝了就能用
#[test]
fn extensions_outlive_the_built_in_feature_they_replaced() {
    let root = TempDir::new().unwrap();
    let place = root.path().join("market");
    small(&place, "m", &["lang-a", "lang-b"], "");
    let works = |arguments: &[&str]| {
        let output = run(root.path(), arguments);
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
    };
    works(&["extension", "marketplace", "add", place.to_str().unwrap()]);
    works(&["extension", "install", "lang-a@m", "--yes"]);
    let record = root.path().join("data/agent-management/plugins/installed/lang-a/install.json");
    let mut saved: Value = serde_json::from_str(&fs::read_to_string(&record).unwrap()).unwrap();
    saved["manifest"]["replaces"] = "tracking".into();
    saved["restore"] = true.into();
    fs::write(&record, saved.to_string()).unwrap();
    let config = root.path().join("config/agent-management/config.toml");
    write(&config, "[plugins]\ndisabled = [\"tracking\", \"lang-b\"]\n");
    works(&["extension", "uninstall", "lang-a"]);
    assert!(!record.exists());
    works(&["extension", "install", "lang-b@m", "--yes"]);
    let left = fs::read_to_string(&config).unwrap();
    assert!(left.contains("tracking") && !left.contains("lang-b"), "{left}");
}

/// protocol 4 是給用 `[[rules]]` 的語言定義宣告的，會執行的 extension 不能用
#[test]
fn only_data_extensions_may_declare_the_protocol_for_ordered_rules() {
    let root = TempDir::new().unwrap();
    let place = root.path().join("market");
    let manifest = |name: &str, rest: &str| {
        let text = format!(r#"{{"protocol":4,"name":"{name}","title":"x",{rest}}}"#);
        write(&place.join(name).join("plugin.json"), &text);
    };
    manifest("lang-a", r#""level":"data","language":"language.toml","contributes":["language"]"#);
    write(
        &place.join("lang-a/language.toml"),
        "extensions = [\"aa\"]\n[[rules]]\nkind = \"keyword\"\npattern = \"go\"\n",
    );
    manifest("tool", r#""bin":"tool","contributes":["statusbar"]"#);
    let list = r#"{"name":"m","plugins":[{"name":"lang-a","source":"lang-a"},{"name":"tool","source":"tool"}]}"#;
    write(&place.join(".agent-management/marketplace.json"), list);
    commit(&place);
    let call = |arguments: &[&str]| {
        let output = run(root.path(), arguments);
        (output.status.success(), String::from_utf8_lossy(&output.stderr).into_owned())
    };
    assert!(call(&["extension", "marketplace", "add", place.to_str().unwrap()]).0);
    assert_eq!(call(&["extension", "install", "lang-a@m", "--yes"]), (true, String::new()));
    let (installed, problem) = call(&["extension", "install", "tool@m", "--yes"]);
    assert!(!installed && problem.contains("uses protocol 4"), "{problem}");
}
