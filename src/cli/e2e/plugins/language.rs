//! 語系的端到端測試：從本機的市集裝語系 plugin，換 App 的語言，再替一個 plugin 選自己的。

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

use crate::end_to_end::{json, run};

const LANGUAGE: &str = "code = \"zh-Hant\"\nname = \"繁體中文\"\n\n[messages]\n\"List themes (the default and installed theme extensions) and mark the one in use\" = \"列出主題\"\n\"No theme {name} (`theme list` shows all of them)\" = \"沒有主題 {name}\"\n";

/// 市集：一個 App 的語系、一個帶翻譯而且要重新啟動的主題
fn market(root: &Path) -> String {
    let repository = root.join("market");
    let files = [
        (
            ".agent-management/marketplace.json",
            r#"{"name":"m","plugins":[
                {"name":"locale-x","source":"locale-x","category":"locale","description":"Chinese"},
                {"name":"theme-x","source":"theme-x","category":"theme","description":"Night","locales":{"zh-Hant":"夜"}}]}"#,
        ),
        (
            "locale-x/plugin.json",
            r#"{"protocol":2,"name":"locale-x","title":"Chinese","level":"data","locale":"messages.toml","contributes":["locale"]}"#,
        ),
        ("locale-x/messages.toml", LANGUAGE),
        (
            "theme-x/plugin.json",
            r#"{"protocol":2,"name":"theme-x","title":"Night","level":"data","theme":"theme.toml","contributes":["theme"],
                "restart":true,"locales":{"zh-Hant":"zh.toml","fr":"fr.toml"}}"#,
        ),
        ("theme-x/theme.toml", "name = \"Night\"\n"),
        ("theme-x/zh.toml", "title = \"午夜\"\n"),
        ("theme-x/fr.toml", "title = \"Minuit\"\n"),
    ];
    for (name, text) in files {
        let file = repository.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    for arguments in [
        &["init", "-q", "-b", "main"][..],
        &["add", "."],
        &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "first"],
    ] {
        assert!(Command::new("git").arg("-C").arg(&repository).args(arguments).status().unwrap().success());
    }
    repository.display().to_string()
}

#[test]
fn the_app_and_each_plugin_can_use_their_own_language() {
    let root = TempDir::new().unwrap();
    let source = market(root.path());
    let call = |arguments: &[&str]| {
        let output = run(root.path(), arguments);
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    };
    let refused = |arguments: &[&str]| {
        let output = run(root.path(), arguments);
        assert!(!output.status.success(), "{arguments:?}");
        String::from_utf8(output.stderr).unwrap()
    };
    let theme = || json(root.path(), &["theme", "list", "--json"])[1]["title"].as_str().unwrap().to_owned();
    call(&["extension", "marketplace", "add", &source]);
    let preview = run(root.path(), &["extension", "install", "theme-x@m"]);
    let preview = String::from_utf8(preview.stdout).unwrap();
    assert!(preview.contains("Takes effect after the window is restarted.") && preview.contains("fr, zh-Hant"));
    // 只裝英文：翻譯留在市集
    call(&["extension", "install", "theme-x@m", "--yes"]);
    assert_eq!(theme(), "Night");
    assert!(refused(&["language", "use", "zh-Hant"]).contains("No language zh-Hant"));
    call(&["extension", "install", "locale-x@m", "--yes"]);
    call(&["language", "use", "zh-Hant"]);
    assert!(call(&["theme", "--help"]).contains("列出主題"));
    assert!(refused(&["theme", "use", "nope"]).contains("沒有主題 nope"));
    assert!(call(&["extension", "marketplace", "list"]).contains("夜"));
    // App 換了，這個 plugin 的翻譯還沒下載
    assert_eq!(theme(), "Night");
    call(&["extension", "language", "add", "zh-Hant"]);
    assert_eq!(theme(), "午夜");
    // 自己選：沒下載的不行，下載了就不跟著 App
    assert!(refused(&["extension", "language", "use", "theme-x", "fr"]).contains("extension language add fr theme-x"));
    call(&["extension", "language", "add", "fr", "theme-x"]);
    call(&["extension", "language", "use", "theme-x", "fr"]);
    assert_eq!(theme(), "Minuit");
    // 重新安裝留著下載過的
    call(&["extension", "install", "theme-x@m", "--yes"]);
    assert_eq!(theme(), "Minuit");
    call(&["extension", "language", "use", "theme-x", "en"]);
    assert_eq!(theme(), "Night");
    call(&["extension", "language", "use", "theme-x"]);
    assert_eq!(theme(), "午夜");
    call(&["extension", "language", "remove", "zh-Hant"]);
    assert_eq!(theme(), "Night");
    // 語系解除安裝後回到英文，設定留著也不出錯
    call(&["extension", "uninstall", "locale-x"]);
    assert!(refused(&["theme", "use", "nope"]).contains("No theme nope"));
    assert_eq!(json(root.path(), &["language", "list", "--json"]).as_array().unwrap().len(), 1);
}
