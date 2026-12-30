//! 預建執行檔的端到端測試。下載用假的 `curl`：真的只走 https，測試不連網。

use std::env;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::process::Command;

use tempfile::TempDir;

use super::scan::{commit, write};
use crate::end_to_end::command;

/// 記下參數，把 `$FAKE/file` 當成下載到的內容；有 `$FAKE/broken` 就寫一半失敗
const CURL: &str = r#"#!/bin/sh
echo "$@" > "$FAKE/arguments"
while [ $# -gt 0 ]; do [ "$1" = "--output" ] && out="$2"; shift; done
if [ -f "$FAKE/broken" ]; then printf ha > "$out"; echo "transfer closed" >&2; exit 18; fi
cp "$FAKE/file" "$out"
"#;

#[test]
fn a_prebuilt_program_is_installed_only_when_it_is_the_one_listed() {
    let root = TempDir::new().unwrap();
    let (place, fake) = (root.path().join("market"), root.path().join("fake"));
    write(&fake.join("curl"), CURL);
    fs::set_permissions(fake.join("curl"), Permissions::from_mode(0o755)).unwrap();
    let digest = |text: &str| {
        write(&fake.join("file"), text);
        let output = Command::new("shasum").args(["-a", "256"]).arg(fake.join("file")).output().unwrap();
        String::from_utf8(output.stdout).unwrap().split_whitespace().next().unwrap().to_owned()
    };
    // 清單寫的是 `listed` 的大小與雜湊；`version` 是執行檔那一邊的版本
    let publish = |listed: &str, version: &str| {
        let one =
            format!(r#"{{"url":"https://example.com/tool","sha256":"{}","size":{}}}"#, digest(listed), listed.len());
        let targets = format!(r#"{{"aarch64-apple-darwin":{one},"x86_64-apple-darwin":{one}}}"#);
        let manifest = format!(
            r#"{{"protocol":2,"name":"tool","title":"x","version":"2","bin":"tool","contributes":["statusbar"],"artifacts":{{"version":"{version}","targets":{targets}}}}}"#
        );
        write(&place.join("tool/plugin.json"), &manifest);
        let list = r#"{"name":"m","plugins":[{"name":"tool","source":"tool"}]}"#;
        write(&place.join(".agent-management/marketplace.json"), list);
        write(&place.join("stamp"), &format!("{listed} {version}"));
        commit(&place);
    };
    let call = |arguments: &[&str]| {
        let path = format!("{}:{}", fake.display(), env::var("PATH").unwrap());
        let output = command(root.path()).args(arguments).env("PATH", path).env("FAKE", &fake).output().unwrap();
        let printed = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8(printed).unwrap())
    };
    let installed = root.path().join("data/agent-management/plugins/installed/tool/bin/tool");
    let install = || call(&["extension", "install", "tool@m", "--yes"]);
    let update = || assert!(call(&["extension", "marketplace", "update", "m"]).0);

    publish("first", "2");
    assert!(call(&["extension", "marketplace", "add", place.to_str().unwrap()]).0);
    // 沒加 `--yes` 只列出會做什麼
    let preview = || call(&["extension", "install", "tool@m"]).1;
    let shown = preview();
    assert!(shown.contains("prebuilt program") && shown.contains("https://example.com/tool"), "{shown}");
    let (done, said) = install();
    assert!(done, "{said}");
    assert_eq!(fs::read_to_string(&installed).unwrap(), "first");
    assert_eq!(fs::metadata(&installed).unwrap().permissions().mode() & 0o777, 0o755);
    let arguments = fs::read_to_string(fake.join("arguments")).unwrap();
    assert!(arguments.starts_with("-q ") && arguments.contains("--proto =https --proto-redir =https"), "{arguments}");

    // 同樣大小、內容不同；大小不同；下載到一半斷掉：都不裝，原本的留著
    for (listed, served, broken) in
        [("other", "fourt", false), ("longer text", "short", false), ("third", "third", true)]
    {
        publish(listed, "2");
        update();
        write(&fake.join("file"), served);
        if broken {
            write(&fake.join("broken"), "");
        }
        let (installs, why) = install();
        let reason = if broken { "transfer closed" } else { "does not match" };
        assert!(!installs && why.contains(reason), "{listed}: {why}");
        assert_eq!(fs::read_to_string(&installed).unwrap(), "first", "{listed}");
    }

    // 執行檔還是舊版的：不下載，改從原始碼建置（這個假的 extension 沒有原始碼，所以失敗）
    fs::remove_file(fake.join("broken")).unwrap();
    publish("first", "1");
    update();
    fs::remove_file(fake.join("arguments")).unwrap();
    let (built, output) = install();
    assert!(!built && !preview().contains("prebuilt program") && !fake.join("arguments").exists(), "{output}");
    assert_eq!(fs::read_to_string(&installed).unwrap(), "first");
}
