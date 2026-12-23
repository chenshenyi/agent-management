//! 管理 Claude Code 本身（版本、登入、plugin、技能、MCP 伺服器）與說明檔的端到端測試；假的 claude 把收到的參數記下來。

use std::fs::{self, Permissions};
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use serde_json::Value;
use tempfile::TempDir;

use super::talk::until;
use crate::end_to_end::{command, json, run};

const FAKE: &str = r#"#!/bin/sh
root=$(dirname "$0"); printf '%s\n' "$*" >> "$root/calls"
case "$*" in
--version) echo "2.1.9 (Claude Code)";;
"auth status --json") echo '{"loggedIn":true,"authMethod":"claude.ai","subscriptionType":"max","email":"someone@example.com","orgName":"Secret Org"}';;
"plugin list --json") echo '[{"id":"lint@tools","version":"1.0","scope":"user","enabled":true}]';;
"plugin list --available --json") echo '{"installed":[],"available":[{"pluginId":"docs@tools","name":"docs","description":"Writes docs","marketplaceName":"tools","source":{"source":"url","url":"https://example.com/docs.git"},"installCount":3}]}';;
"-p /skill-doctor"*) printf '  skill  source  context  7d tokens  uses  last used\n  pdf    user    ~150     -          2×    4 days\n';;
"mcp list --json") echo '{"name":"notes","type":"http","displayUrl":"https://example.com/hidden/mcp?key=hidden","state":"connected"}';;
"mcp get notes") echo '  Scope: User config (every project)';;
"mcp add-json"*) cat > "$root/server"; if [ -e "$root/refuse" ]; then echo "bad header top-secret for https://example.com/s/path-token/mcp" >&2; exit 1; fi;;
esac
"#;

struct Setup {
    root: TempDir,
}

impl Setup {
    fn new() -> Self {
        let root = TempDir::new().unwrap();
        let fake = root.path().join("fake");
        fs::write(&fake, FAKE).unwrap();
        fs::set_permissions(&fake, Permissions::from_mode(0o755)).unwrap();
        let made = Self { root };
        assert!(made.run(&["config", "set", "claude.program", fake.to_str().unwrap()]).status.success());
        made
    }

    fn path(&self) -> &Path {
        self.root.path()
    }

    fn run(&self, arguments: &[&str]) -> Output {
        run(self.path(), arguments)
    }

    fn json(&self, arguments: &[&str]) -> Value {
        json(self.path(), arguments)
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.path().join("calls")).unwrap_or_default()
    }

    fn with_input(&self, arguments: &[&str], input: &str) -> Output {
        let mut child = command(self.path())
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }
}

#[test]
fn the_account_is_neither_shown_nor_kept() {
    let setup = Setup::new();
    let shown = setup.json(&["claude", "status", "--json"]);
    assert_eq!((&shown["version"], &shown["plan"]), (&"2.1.9".into(), &"max".into()));
    let kept = fs::read_to_string(setup.path().join("state/agent-management/sign-in.json")).unwrap();
    for text in [shown.to_string(), kept] {
        assert!(!text.contains("someone") && !text.contains("Secret"), "{text}");
    }
}

#[test]
fn a_plugin_is_only_installed_after_its_source_was_shown() {
    let setup = Setup::new();
    assert_eq!(setup.json(&["claude", "plugin", "list", "--json"])[0]["id"], "lint@tools");
    let asked = setup.run(&["claude", "plugin", "install", "docs@tools"]);
    assert!(!asked.status.success());
    assert!(String::from_utf8_lossy(&asked.stdout).contains("https://example.com/docs.git"));
    assert!(!setup.calls().contains("plugin install"));
    assert!(setup.run(&["claude", "plugin", "install", "docs@tools", "--yes"]).status.success());
    assert!(setup.calls().contains("plugin install -s user docs@tools"));
    assert!(setup.run(&["claude", "plugin", "disable", "lint@tools"]).status.success());
    assert!(setup.calls().contains("plugin disable -s user lint@tools"));
    // agent 可以看，不能替自己裝東西
    let refused = command(setup.path())
        .args(["claude", "plugin", "install", "other@tools", "--yes"])
        .env("CLAUDECODE", "1")
        .output()
        .unwrap();
    assert!(!refused.status.success() && !setup.calls().contains("other@tools"));
}

#[test]
fn what_is_turned_off_here_reaches_the_agents_started_here() {
    let setup = Setup::new();
    let skill = || setup.json(&["claude", "skill", "list", "--json"])[0].clone();
    assert_eq!((&skill()["name"], &skill()["enabled"]), (&"pdf".into(), &true.into()));
    assert!(setup.run(&["claude", "skill", "disable", "pdf"]).status.success());
    assert!(setup.run(&["claude", "mcp", "disable", "notes"]).status.success());
    assert_eq!(skill()["enabled"], false);
    let work = setup.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let made = setup.json(&["new", "--dir", work.to_str().unwrap(), "--title", "x", "--json"]);
    assert!(setup.run(&["send", made["id"].as_str().unwrap(), "hi"]).status.success());
    // 在背景啟動
    until("claude 啟動", || setup.calls().contains("--session-id"));
    let calls = setup.calls();
    let launch = calls.lines().find(|line| line.contains("--session-id")).unwrap();
    assert!(launch.contains(r#""skillOverrides":{"pdf":"off"}"#) && launch.contains(r#""serverName":"notes""#));
}

#[test]
fn keys_of_a_server_stay_out_of_arguments_and_messages() {
    let setup = Setup::new();
    let listed = setup.json(&["claude", "mcp", "list", "--json"]);
    assert_eq!(listed[0]["url"], "https://example.com/…");
    let add = ["claude", "mcp", "add", "docs", "https://example.com/s/path-token/mcp", "--secrets"];
    assert!(setup.with_input(&add, "Authorization=top-secret\n").status.success());
    assert!(fs::read_to_string(setup.path().join("server")).unwrap().contains("top-secret"));
    fs::write(setup.path().join("refuse"), "").unwrap();
    let refused = setup.with_input(&add, "Authorization=top-secret\n");
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success() && said.contains("bad header") && !said.contains("top-secret"), "{said}");
    assert!(!said.contains("path-token"), "{said}");
    assert!(!setup.calls().contains("top-secret"));
    assert!(setup.run(&["claude", "mcp", "remove", "notes"]).status.success());
    assert!(setup.calls().contains("mcp remove -s user notes"));
}

#[test]
fn instruction_files_are_made_shown_and_replaced() {
    let setup = Setup::new();
    let work = fs::canonicalize(setup.path()).unwrap().join("work");
    fs::create_dir_all(&work).unwrap();
    let folder = work.to_str().unwrap();
    let list = || setup.json(&["memory", "list", "--dir", folder, "--json"]).as_array().unwrap().len();
    assert_eq!(list(), 0);
    let made = setup.json(&["memory", "new", "--dir", folder, "--json"]);
    let file = PathBuf::from(made["path"].as_str().unwrap());
    assert_eq!((file.as_path(), list()), (work.join("CLAUDE.md").as_path(), 1));
    let file = file.to_str().unwrap();
    assert!(setup.with_input(&["memory", "write", file, "--dir", folder], "Use tabs.\n").status.success());
    assert_eq!(setup.json(&["memory", "show", file, "--dir", folder, "--json"])["text"], "Use tabs.\n");
    // 清單以外的檔案不碰
    let other = work.join("notes.md");
    fs::write(&other, "x").unwrap();
    assert!(!setup.with_input(&["memory", "write", other.to_str().unwrap(), "--dir", folder], "y").status.success());
    assert_eq!(fs::read_to_string(&other).unwrap(), "x");
    // 已經有的不重做，也不花額度
    assert!(!setup.run(&["memory", "new", "--generate", "--dir", folder]).status.success());
    assert!(!setup.calls().contains("--session-id"));
}
