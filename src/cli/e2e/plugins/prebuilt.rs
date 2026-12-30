//! 預建執行檔的端到端測試。下載用假的 `curl`：真的只走 https，測試不連網。

use std::env;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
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

/// 一個只有 `tool` 的市集，加上假的 `curl`
struct Stage {
    root: TempDir,
}

impl Stage {
    fn new() -> Self {
        let stage = Self { root: TempDir::new().unwrap() };
        let curl = stage.fake("curl");
        write(&curl, CURL);
        fs::set_permissions(curl, Permissions::from_mode(0o755)).unwrap();
        stage
    }

    fn fake(&self, name: &str) -> PathBuf {
        self.root.path().join("fake").join(name)
    }

    /// 清單寫的是 `listed` 的大小與雜湊；`version` 是執行檔那一邊的版本（原始碼那邊固定是 2）
    fn publish(&self, listed: &str, version: &str) {
        let place = self.root.path().join("market");
        write(&self.fake("file"), listed);
        let output = Command::new("shasum").args(["-a", "256"]).arg(self.fake("file")).output().unwrap();
        let printed = String::from_utf8(output.stdout).unwrap();
        let sha256 = printed.split_whitespace().next().unwrap();
        let one = format!(r#"{{"url":"https://example.com/tool","sha256":"{sha256}","size":{}}}"#, listed.len());
        let targets = format!(r#"{{"aarch64-apple-darwin":{one},"x86_64-apple-darwin":{one}}}"#);
        let artifacts = format!(r#"{{"version":"{version}","targets":{targets}}}"#);
        let manifest = format!(
            r#"{{"protocol":2,"name":"tool","title":"x","version":"2","bin":"tool","contributes":["statusbar"],"artifacts":{artifacts}}}"#
        );
        write(&place.join("tool/plugin.json"), &manifest);
        let list = r#"{"name":"m","plugins":[{"name":"tool","source":"tool"}]}"#;
        write(&place.join(".agent-management/marketplace.json"), list);
        write(&place.join("stamp"), &format!("{listed} {version}"));
        commit(&place);
    }

    fn call(&self, arguments: &[&str]) -> (bool, String) {
        let path = format!("{}:{}", self.root.path().join("fake").display(), env::var("PATH").unwrap());
        let mut asked = command(self.root.path());
        asked.args(arguments).env("PATH", path).env("FAKE", self.root.path().join("fake"));
        let output = asked.output().unwrap();
        let printed = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8(printed).unwrap())
    }

    /// 沒加 `--yes` 只列出會做什麼
    fn preview(&self) -> String {
        self.call(&["extension", "install", "tool@m"]).1
    }

    fn install(&self) -> (bool, String) {
        self.call(&["extension", "install", "tool@m", "--yes"])
    }

    fn update(&self) {
        assert!(self.call(&["extension", "marketplace", "update", "m"]).0);
    }

    fn installed(&self) -> PathBuf {
        self.root.path().join("data/agent-management/plugins/installed/tool/bin/tool")
    }

    /// 市集加好、第一版裝好
    fn with_the_first_version() -> Self {
        let stage = Self::new();
        stage.publish("first", "2");
        let place = stage.root.path().join("market");
        assert!(stage.call(&["extension", "marketplace", "add", place.to_str().unwrap()]).0);
        let (done, said) = stage.install();
        assert!(done, "{said}");
        stage
    }
}

#[test]
fn a_listed_program_is_downloaded_over_https_and_installed() {
    let stage = Stage::with_the_first_version();
    let shown = stage.preview();
    assert!(shown.contains("prebuilt program") && shown.contains("https://example.com/tool"), "{shown}");
    assert_eq!(fs::read_to_string(stage.installed()).unwrap(), "first");
    assert_eq!(fs::metadata(stage.installed()).unwrap().permissions().mode() & 0o777, 0o755);
    let arguments = fs::read_to_string(stage.fake("arguments")).unwrap();
    assert!(arguments.starts_with("-q ") && arguments.contains("--proto =https --proto-redir =https"), "{arguments}");
}

/// 同樣大小、內容不同；大小不同；下載到一半斷掉：都不裝，原本的留著
#[test]
fn a_download_that_is_not_the_listed_file_leaves_the_installed_one() {
    let stage = Stage::with_the_first_version();
    let wrong = [("other", "fourt", false), ("longer text", "short", false), ("third", "third", true)];
    for (listed, served, broken) in wrong {
        stage.publish(listed, "2");
        stage.update();
        write(&stage.fake("file"), served);
        if broken {
            write(&stage.fake("broken"), "");
        }
        let (done, said) = stage.install();
        let reason = if broken { "transfer closed" } else { "does not match" };
        assert!(!done && said.contains(reason), "{listed}: {said}");
        assert_eq!(fs::read_to_string(stage.installed()).unwrap(), "first", "{listed}");
    }
}

/// 執行檔還是舊版的：不下載，改從原始碼建置（這個假的 extension 沒有原始碼，所以失敗）
#[test]
fn a_program_built_for_another_version_is_not_downloaded() {
    let stage = Stage::with_the_first_version();
    stage.publish("first", "1");
    stage.update();
    fs::remove_file(stage.fake("arguments")).unwrap();
    assert!(!stage.preview().contains("prebuilt program"));
    let (done, said) = stage.install();
    assert!(!done && !stage.fake("arguments").exists(), "{said}");
    assert_eq!(fs::read_to_string(stage.installed()).unwrap(), "first");
}
