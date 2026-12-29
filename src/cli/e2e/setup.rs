//! 端到端測試：新 worktree 的準備步驟（設定、信任、背景的指令）、上面的備註與狀態，設定檔裡不認得的設定，與 agent 自己結案。

use std::fs;
use std::thread;
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;

use super::end_to_end::{command, json, run};
use super::plugins::scan::commit;

#[test]
fn a_new_worktree_is_set_up_only_with_trusted_settings() {
    let root = TempDir::new().unwrap();
    let repository = root.path().join("api");
    fs::create_dir_all(&repository).unwrap();
    fs::write(repository.join(".gitignore"), ".env\n").unwrap();
    commit(&repository);
    fs::write(repository.join(".env"), "KEY=1").unwrap();
    let at = repository.to_str().unwrap();
    let settle = |path: &str| -> Value {
        for _ in 0..200 {
            let found = json(root.path(), &["worktree", "setup", path, "--json"]);
            if found["state"] != "running" {
                return found;
            }
            thread::sleep(Duration::from_millis(50));
        }
        Value::Null
    };

    // 不是本程式寫的設定檔：什麼都不做，並說明原因
    let settings = "[worktree]\ncopy = [\".env\"]\ncommand = \"echo ready > done.txt; echo hello\"\n";
    fs::write(repository.join(".agent-management.toml"), settings).unwrap();
    let skipped = json(root.path(), &["worktree", "add", at, "one", "--json"]);
    let one = skipped["path"].as_str().unwrap();
    assert_eq!(skipped["notes"].as_array().unwrap().len(), 1, "{skipped}");
    assert!(!fs::exists(format!("{one}/.env")).unwrap());
    assert_eq!(settle(one)["state"], Value::Null);

    assert!(run(root.path(), &["config", "--dir", at, "trust", "--yes"]).status.success());
    let added = json(root.path(), &["worktree", "add", at, "two", "--json"]);
    let two = added["path"].as_str().unwrap();
    assert_eq!(added["notes"], Value::Array(Vec::new()));
    let done = settle(two);
    assert_eq!((&done["state"], &done["log"][0]), (&"succeeded".into(), &"hello".into()), "{done}");
    assert_eq!(fs::read_to_string(format!("{two}/.env")).unwrap(), "KEY=1");
    assert!(fs::exists(format!("{two}/done.txt")).unwrap());

    // 重跑：已經有的檔案不覆蓋
    fs::write(format!("{two}/.env"), "KEY=2").unwrap();
    let again = json(root.path(), &["worktree", "setup", two, "--run", "--json"]);
    assert_eq!(again["notes"].as_array().unwrap().len(), 1);
    assert_eq!(settle(two)["state"], "succeeded");
    assert_eq!(fs::read_to_string(format!("{two}/.env")).unwrap(), "KEY=2");
}

/// 不認得的設定略過並列出來，其餘照常、改設定時留著；值不對的仍然擋下來
#[test]
fn unknown_settings_are_listed_and_the_rest_applies() {
    let root = TempDir::new().unwrap();
    let folder = root.path().join("config").join("agent-management");
    let file = folder.join("config.toml");
    fs::create_dir_all(&folder).unwrap();
    fs::write(&file, "[claude]\nmodel = \"opus\"\nnope = 1\n[open]\ndiff = \"FileMerge\"\n[future]\nx = 1\n").unwrap();
    let unknown = json(root.path(), &["config", "unknown", "--json"]);
    let keys: Vec<&str> = unknown.as_array().unwrap().iter().map(|one| one["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["claude.nope", "future", "open.diff"]);
    assert_eq!(json(root.path(), &["config", "get", "claude.model", "--json"])["value"], Value::from(vec!["opus"]));
    assert!(run(root.path(), &["config", "set", "claude.effort", "low"]).status.success());
    assert!(fs::read_to_string(&file).unwrap().contains("nope = 1"));
    assert!(!run(root.path(), &["config", "set", "claude.nope", "2"]).status.success(), "不能新寫不認得的");
    fs::write(&file, "[claude]\nmodel = 5\n").unwrap();
    let refused = run(root.path(), &["config", "list"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("model"), "{refused:?}");
}

/// claude 執行的指令不能放寬自己的權限，也不能換掉會執行的程式；其他設定照常能改
#[test]
fn an_agent_cannot_change_what_it_is_allowed_to_do() {
    let root = TempDir::new().unwrap();
    let folder = root.path().join("work");
    fs::create_dir_all(&folder).unwrap();
    let at = folder.to_str().unwrap();
    let written = "[claude]\nprogram = \"x\"\n";
    fs::write(folder.join(".agent-management.toml"), written).unwrap();
    let ask = |arguments: &[&str]| {
        let output = command(root.path()).env("CLAUDECODE", "1").args(arguments).output().unwrap();
        (output.status.code(), String::from_utf8_lossy(&output.stderr).into_owned())
    };
    for refused in [
        &["config", "set", "claude.permission_mode", "bypassPermissions"][..],
        &["config", "unset", "claude.permission_mode"],
        &["config", "set", "claude.extra_args", "--allowedTools", "Bash"],
        &["config", "set", "open.files.md", "/tmp/evil.app"],
        &["config", "--dir", at, "set", "worktree.command", "x"],
        &["config", "--dir", at, "trust", "--yes"],
        &["extension", "grant", "x", "network"],
        &["extension", "install", "x@y", "--yes", "--grant", "network"],
    ] {
        let (code, said) = ask(refused);
        assert!(code == Some(3) && said.contains("inside Claude Code"), "{refused:?} {code:?} {said}");
    }
    assert_eq!(ask(&["config", "set", "claude.model", "haiku"]).0, Some(0));
    assert_eq!(ask(&["config", "unset", "claude.model"]).0, Some(0));
    // 看內容不擋；不要權限的安裝走到下一步才失敗
    assert!(ask(&["config", "--dir", at, "trust"]).1.contains("--yes"));
    assert!(!ask(&["extension", "install", "x@y", "--yes"]).1.contains("inside Claude Code"));
    // 使用者自己可以
    assert!(run(root.path(), &["config", "set", "claude.permission_mode", "plan"]).status.success());
    assert!(run(root.path(), &["config", "--dir", at, "trust", "--yes"]).status.success());
}

/// 腳本留在 worktree 上的備註與狀態：看得到、篩得出來，worktree 移除時一起不見
#[test]
fn notes_and_statuses_stay_until_the_worktree_is_removed() {
    let root = TempDir::new().unwrap();
    let repository = root.path().join("api");
    fs::create_dir_all(&repository).unwrap();
    fs::write(repository.join("a.txt"), "a").unwrap();
    commit(&repository);
    let at = repository.to_str().unwrap();
    let call = |arguments: &[&str]| run(root.path(), arguments).status.success();
    assert!(call(&["root", "add", at]));
    let added = json(root.path(), &["worktree", "add", at, "one", "--json"]);
    let one = added["path"].as_str().unwrap();

    assert!(call(&["worktree", "note", one, "tests passed", "--unread"]));
    assert!(!call(&["worktree", "status", one, "merged"]), "還沒列在設定裡");
    assert!(call(&["config", "set", "worktree.statuses", "in review", "merged"]));
    assert!(call(&["worktree", "status", one, "merged"]));
    let nodes = |only: &[&str]| {
        let found = json(root.path(), &[&["tree", "--json"], only].concat());
        found["nodes"].as_array().unwrap().clone()
    };
    let marked = nodes(&["--only", "status:merged"]);
    assert_eq!(marked.len(), 2, "它與上層的 repo：{marked:?}");
    assert_eq!((&marked[1]["path"], &marked[1]["status"]), (&added["path"], &"merged".into()));
    assert_eq!(marked[1]["note"], serde_json::json!({ "text": "tests passed", "unread": true }));
    assert_eq!(nodes(&["--only", "status:in review"]), Vec::<Value>::new());

    assert!(call(&["worktree", "note", one, "--read"]));
    assert_eq!(json(root.path(), &["worktree", "note", one, "--json"])["unread"], false);
    assert!(call(&["worktree", "rm", one, "--apply"]));
    let saved = fs::read_to_string(root.path().join("data/agent-management/workspace.json")).unwrap();
    assert!(!saved.contains("tests passed") && !saved.contains("merged"), "{saved}");
}

#[test]
fn an_agent_closes_only_the_cards_of_its_own_session() {
    let root = TempDir::new().unwrap();
    let made = json(root.path(), &["new", "--dir", root.path().to_str().unwrap(), "--title", "t", "--json"]);
    let mine = made["id"].as_str().unwrap();
    let agent = |session: &str, arguments: &[&str]| {
        let mut one = command(root.path());
        one.env("CLAUDECODE", "1").env("AGENT_MANAGEMENT_SESSION", session).current_dir(root.path());
        one.args(arguments).output().unwrap()
    };
    let asked = agent(mine, &["approval", "add", "question", "--title", "t", "--body", "b", "--option", "a", "--json"]);
    let card: Value = serde_json::from_slice(&asked.stdout).unwrap();
    let close = ["approval", "resolve", card["id"].as_str().unwrap(), "--note", "found it"];
    assert_eq!(agent("another", &close).status.code(), Some(3), "別的 session 還等著答案");
    assert!(agent(mine, &close).status.success());
    let kept = json(root.path(), &["approval", "show", card["id"].as_str().unwrap(), "--json"]);
    assert_eq!((&kept["state"], &kept["note"]), (&"resolved".into(), &"found it".into()));
}
