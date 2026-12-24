//! 語言掃描的端到端測試：市集與匯入的資料夾都在暫存目錄。

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

use crate::end_to_end::{json, run};

/// 語言 plugin：名稱、認得的副檔名
const LANGUAGES: [(&str, &str); 5] = [("a", "aa"), ("b", "bb"), ("c", "cc"), ("d", "dd"), ("e", "ee")];

pub fn write(file: &Path, text: &str) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

pub fn commit(repository: &Path) {
    for arguments in [
        &["init", "-q", "-b", "main"][..],
        &["add", "."],
        &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "next"],
    ] {
        assert!(Command::new("git").arg("-C").arg(repository).args(arguments).status().unwrap().success());
    }
}

pub fn market(repository: &Path) {
    let mut entries = Vec::new();
    for (name, extension) in LANGUAGES {
        entries.push(format!(r#"{{"name":"lang-{name}","source":"{name}","category":"language","description":"x"}}"#));
        let manifest = format!(
            r#"{{"protocol":2,"name":"lang-{name}","title":"{name}","level":"data","language":"language.toml","contributes":["language"]}}"#
        );
        write(&repository.join(name).join("plugin.json"), &manifest);
        write(&repository.join(name).join("language.toml"), &format!("extensions = [\"{extension}\"]\n"));
    }
    // 定義檔不見了的：略過它，其他的照樣列出
    entries.push(r#"{"name":"lang-broken","source":"broken","category":"language","description":"x"}"#.to_owned());
    write(
        &repository.join("broken/plugin.json"),
        r#"{"protocol":2,"name":"lang-broken","title":"x","level":"data","language":"language.toml","contributes":["language"]}"#,
    );
    let list = format!(r#"{{"name":"m","plugins":[{}]}}"#, entries.join(","));
    write(&repository.join(".agent-management/marketplace.json"), &list);
    commit(repository);
}

fn names(report: &Value, section: &str, key: &str) -> Vec<String> {
    let all = report[section].as_array().unwrap();
    all.iter().map(|one| one[key].as_str().unwrap().to_owned()).collect()
}

#[test]
fn a_scan_sorts_the_languages_and_changes_only_what_was_asked_for() {
    let root = TempDir::new().unwrap();
    let (repository, code) = (root.path().join("market"), root.path().join("code"));
    market(&repository);
    let call = |arguments: &[&str]| {
        let output = run(root.path(), arguments);
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
    };
    let scan = |more: &[&str]| json(root.path(), &[&["extension", "scan", "--json"], more].concat());
    call(&["extension", "marketplace", "add", repository.to_str().unwrap()]);
    // 沒有匯入資料夾就沒有東西可掃
    assert!(!run(root.path(), &["extension", "scan"]).status.success());
    // a、b 有檔案；c、d 沒有；zz 沒有 plugin；被忽略的 ee 不算
    for (name, text) in
        [("1.aa", "x"), ("2.aa", "x"), ("1.bb", "x"), ("1.zz", "x"), ("1.ee", "x"), (".gitignore", "*.ee\n")]
    {
        write(&code.join(name), text);
    }
    call(&["root", "add", code.to_str().unwrap()]);
    for name in ["lang-b@m", "lang-c@m", "lang-d@m"] {
        call(&["extension", "install", name, "--yes"]);
    }
    let report = scan(&[]);
    assert_eq!(names(&report, "missing", "spec"), ["lang-a@m"]);
    assert_eq!(report["missing"][0]["types"][0]["files"], 2);
    assert_eq!(names(&report, "unsupported", "type"), [".gitignore", ".zz"]);
    assert_eq!(names(&report, "unused", "name"), ["lang-c", "lang-d"]);
    // 一種檔案在哪些位置
    let places = scan(&["--files", ".aa"]);
    let paths: Vec<&str> = places["paths"].as_array().unwrap().iter().map(|one| one.as_str().unwrap()).collect();
    assert_eq!(places["files"], 2);
    assert!(paths[0].ends_with("/code/1.aa") && paths[1].ends_with("/code/2.aa"), "{paths:?}");
    let refused = run(root.path(), &["extension", "scan", "--files", ".nope"]);
    assert_eq!(refused.status.code(), Some(3));
    let gone = run(root.path(), &["open-file", "--reveal", code.join("gone").to_str().unwrap()]);
    assert_eq!(gone.status.code(), Some(3));
    // 停用但用得到的：不是沒裝，也不是沒用到
    call(&["extension", "disable", "lang-b"]);
    let without_b = scan(&[]);
    assert_eq!(without_b["disabled"][0], "b");
    assert_eq!(names(&without_b, "unused", "name"), ["lang-c", "lang-d"]);
    // 留著的不裝也不移除
    scan(&["--install", "--keep", "lang-a"]);
    assert_eq!(names(&scan(&[]), "missing", "name"), ["lang-a"]);
    scan(&["--install", "--uninstall", "--keep", "lang-d"]);
    let left = scan(&[]);
    assert_eq!(names(&left, "missing", "name"), Vec::<String>::new());
    assert_eq!(names(&left, "unused", "name"), ["lang-d"]);
}
