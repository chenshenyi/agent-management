//! 只規劃與「以後都允許」的端到端測試：用假的 claude，記下它拿到的參數。

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::thread;
use std::time::Duration;

use tempfile::TempDir;

use super::end_to_end::{command, json, run};

/// 只規劃時回一份計畫，其他時候照做；兩種都慢一點，才來得及排隊
const FAKE: &str = r#"#!/bin/sh
case "$1" in --help) echo "--permission-prompt-tool"; exit;; esac
printf '%s\n' "$*" >> "$(dirname "$0")/calls"
cat >> "$(dirname "$0")/prompts"; echo >> "$(dirname "$0")/prompts"
sleep 1
case "$*" in
*"--permission-mode plan"*) echo '{"type":"result","result":"","permission_denials":[{"tool_name":"ExitPlanMode","tool_input":{"plan":"1. change a.txt"}}]}';;
*) echo '{"type":"result","result":"done"}';;
esac
"#;

fn state(root: &Path, id: &str) -> String {
    json(root, &["show", id, "--json"])["state"].as_str().unwrap().to_owned()
}

fn wait_for(root: &Path, id: &str, wanted: &str) {
    for _ in 0..100 {
        if state(root, id) == wanted {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
    panic!("還是 {}，不是 {wanted}", state(root, id));
}

#[test]
fn a_plan_is_carried_out_only_after_the_user_approves_it() {
    let root = TempDir::new().unwrap();
    let work = root.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let fake = root.path().join("fake");
    fs::write(&fake, FAKE).unwrap();
    fs::set_permissions(&fake, Permissions::from_mode(0o755)).unwrap();
    let call = |arguments: &[&str]| {
        let output = run(root.path(), arguments);
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
    };
    let folder = work.to_str().unwrap();
    call(&["config", "set", "claude.program", fake.to_str().unwrap()]);
    let made = json(root.path(), &["new", "--dir", folder, "--title", "plan", "--json"]);
    let id = made["id"].as_str().unwrap();
    call(&["options", id, "--mode", "plan", "--style", "Learning"]);
    call(&["allowed", "add", "Bash(npm install *)", "--dir", folder]);
    call(&["send", id, "first"]);
    call(&["send", id, "second"]);

    // 計畫等著看：排隊的不接著送，也算在待處理裡
    wait_for(root.path(), id, "plan_ready");
    assert_eq!(json(root.path(), &["plan", id, "--json"]), "1. change a.txt");
    assert_eq!(json(root.path(), &["queue", id, "--json"])["queued"].as_array().unwrap().len(), 1);
    assert_eq!(json(root.path(), &["waiting", "--json"])[0]["kind"], "plan_ready");

    // agent 不能替使用者同意、換模式或放行
    for refused in [&["plan", id, "--approve"][..], &["options", id, "--mode", "auto"], &["allowed", "add", "Bash(x)"]]
    {
        let output = command(root.path()).env("CLAUDECODE", "1").args(refused).output().unwrap();
        assert_eq!(output.status.code(), Some(3), "{refused:?}");
    }

    call(&["plan", id, "--approve"]);
    wait_for(root.path(), id, "done");
    assert!(!run(root.path(), &["plan", id]).status.success());
    let calls = fs::read_to_string(root.path().join("calls")).unwrap();
    let modes: Vec<bool> = calls
        .lines()
        .filter(|line| line.contains("--print"))
        .map(|line| line.contains("--permission-mode plan"))
        .collect();
    assert_eq!(modes, [true, false, false], "{calls}");
    assert_eq!(calls.matches(r#""allow":["Bash(npm install *)"]"#).count(), 3, "{calls}");
    assert_eq!(calls.matches(r#""outputStyle":"Learning""#).count(), 3, "{calls}");
    let prompts = fs::read_to_string(root.path().join("prompts")).unwrap();
    let given: Vec<&str> = prompts.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(given, ["first", "The plan is approved. Carry it out.", "second"]);

    let rules = json(root.path(), &["allowed", "list", "--json"]);
    assert_eq!(rules.as_object().unwrap().len(), 1);
    call(&["allowed", "rm", "Bash(npm install *)", "--dir", folder]);
    assert_eq!(json(root.path(), &["allowed", "list", "--json"]), serde_json::json!({}));
}

/// 「以後都允許」被移除：在寫任何檔案之前就拒絕，還是可以只允許這一次
#[test]
fn allowing_from_now_on_is_refused_when_that_extension_is_removed() {
    let root = TempDir::new().unwrap();
    let work = root.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let made = json(root.path(), &["new", "--dir", work.to_str().unwrap(), "--title", "t", "--json"]);
    let id = made["id"].as_str().unwrap();
    let state = root.path().join("state/agent-management/sessions").join(id);
    let (ask, answer) = (state.join("ask.json"), state.join("answer.json"));
    fs::write(&ask, r#"{"id":"r1","tool":"Bash","detail":"npm install","rule":"Bash(npm install *)"}"#).unwrap();
    assert!(run(root.path(), &["extension", "disable", "allowed"]).status.success());
    let refused = run(root.path(), &["approve", id, "--always"]);
    assert_eq!(refused.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("extension enable allowed"));
    assert!(ask.exists() && !answer.exists());
    assert!(!root.path().join("data/agent-management/allowed.json").exists());
    assert!(run(root.path(), &["approve", id]).status.success());
    assert!(answer.exists());
}

/// 記下拿到的話；第一句拖很久，等著被打斷
const SLOW: &str = r#"#!/bin/sh
case "$*" in *--print*) ;; *) exit;; esac
said=$(cat); printf '%s\n' "$said" >> "$(dirname "$0")/prompts"
[ "$said" = long ] && sleep 60
[ "$said" = bad ] && exit 1
echo '{"type":"result","result":"done"}'
"#;

#[test]
fn a_queued_message_can_interrupt_the_agent_and_the_others_follow() {
    let root = TempDir::new().unwrap();
    let work = root.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let fake = root.path().join("fake");
    fs::write(&fake, SLOW).unwrap();
    fs::set_permissions(&fake, Permissions::from_mode(0o755)).unwrap();
    let call = |arguments: &[&str]| {
        let output = run(root.path(), arguments);
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
    };
    let prompts = || fs::read_to_string(root.path().join("prompts")).unwrap_or_default();
    let start = |id: &str| {
        call(&["send", id, "long"]);
        for _ in 0..500 {
            if prompts() == "long\n" {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("{:?}", prompts());
    };
    call(&["config", "set", "claude.program", fake.to_str().unwrap()]);
    let made = json(root.path(), &["new", "--dir", work.to_str().unwrap(), "--title", "t", "--json"]);
    let id = made["id"].as_str().unwrap();
    let gone = root.path().join("gone.txt");
    fs::write(&gone, "x").unwrap();
    start(id);
    call(&["send", id, "one"]);
    call(&["send", id, "two"]);
    call(&["send", id, "lost", "--attach", gone.to_str().unwrap()]);
    fs::remove_file(&gone).unwrap();
    // 送不出去的（附件不見、沒有這一則）：正在跑的不停，排著的不動
    for refused in ["3", "9"] {
        let output = run(root.path(), &["queue", id, "--now", refused]);
        assert!(!output.status.success(), "{refused}");
        assert_eq!(state(root.path(), id), "running", "{refused}");
    }
    call(&["queue", id, "--remove", "3"]);
    call(&["queue", id, "--now", "2"]);
    wait_for(root.path(), id, "done");
    assert_eq!(prompts(), "long\ntwo\none\n");
    // 沒在跑（這一輪失敗，排著的留著）：直接送那一則，成功後接著送其他的
    fs::write(root.path().join("prompts"), "").unwrap();
    start(id);
    for later in ["bad", "three", "four"] {
        call(&["send", id, later]);
    }
    call(&["queue", id, "--now", "1"]);
    wait_for(root.path(), id, "failed");
    call(&["queue", id, "--now", "2"]);
    wait_for(root.path(), id, "done");
    assert_eq!(prompts(), "long\nbad\nfour\nthree\n");
}
