//! 目標、旁問與分支的端到端測試：用假的 claude，它照真的那樣把狀態寫進對話紀錄。

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::thread;
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;

use crate::end_to_end::{command, json, run};
use crate::plugins::scan::commit;

/// 目標：寫下設定與一次沒達成的檢查；清掉也寫紀錄。旁問只回答，不寫紀錄。分支複製一份
const FAKE: &str = r#"#!/bin/sh
root=$(dirname "$0"); log="$root/claude/projects/x"; mkdir -p "$log"
case "$1" in --help) echo "--permission-prompt-tool"; exit;; agents) echo '[]'; exit;; esac
printf '%s\n' "$*" >> "$root/calls"
previous=; id=; new=
for one in "$@"; do
  case "$previous" in --session-id) new=$one; [ -n "$id" ] || id=$one;; --resume) id=$one;; esac
  previous=$one
done
case "$*" in
*--no-session-persistence*) echo '{"type":"result","result":"because it is short"}'; exit;;
*--fork-session*) cp "$log/$id.jsonl" "$log/$new.jsonl"; echo '{"type":"result","result":"x"}'; exit;;
*"/goal clear") echo '{"type":"attachment","attachment":{"type":"goal_status","met":true,"sentinel":true,"condition":"x"}}' >> "$log/$id.jsonl"; exit;;
esac
prompt=$(cat)
case "$prompt" in
/goal*) condition=${prompt#/goal }
  echo '{"type":"attachment","attachment":{"type":"goal_status","met":false,"sentinel":true,"condition":"'"$condition"'"}}' >> "$log/$id.jsonl"
  echo '{"type":"attachment","attachment":{"type":"goal_status","met":false,"condition":"'"$condition"'","reason":"two fail"}}' >> "$log/$id.jsonl"
  sleep "$(cat "$root/slow" 2>/dev/null || echo 0)";;
*) echo '{"type":"user","message":{"content":"'"$prompt"'"}}' >> "$log/$id.jsonl"; sleep 1;;
esac
echo '{"type":"result","result":"done"}'
"#;

fn ok(root: &Path, arguments: &[&str]) {
    let output = run(root, arguments);
    assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
}

pub fn until(what: &str, ready: impl Fn() -> bool) {
    for _ in 0..100 {
        if ready() {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
    panic!("等不到：{what}");
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap().to_owned()
}

/// 測試用的 repo 與一個 session
pub fn prepare(root: &Path) -> String {
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("a.txt"), "a").unwrap();
    commit(&work);
    let fake = root.join("fake");
    fs::write(&fake, FAKE).unwrap();
    fs::set_permissions(&fake, Permissions::from_mode(0o755)).unwrap();
    ok(root, &["config", "set", "claude.program", fake.to_str().unwrap()]);
    text(&json(root, &["new", "--dir", work.to_str().unwrap(), "--title", "talk", "--json"]), "id")
}

#[test]
fn a_goal_follows_the_message_and_can_be_dropped_while_running() {
    let root = TempDir::new().unwrap();
    let id = &prepare(root.path());
    let goal = || json(root.path(), &["goal", id, "--json"]);
    assert_eq!(goal(), Value::Null);
    fs::write(root.path().join("slow"), "30").unwrap();
    ok(root.path(), &["goal", id, "all tests pass", "--message", "fix it"]);
    until("目標", || goal()["rounds"] == 1);
    assert_eq!((text(&goal(), "condition"), text(&goal(), "reason")), ("all tests pass".into(), "two fail".into()));
    // 先送的訊息自己是一問
    assert_eq!(json(root.path(), &["show", id, "--turns", "--json"])[0]["question"], "fix it");
    assert_eq!(json(root.path(), &["show", id, "--json"])["state"], "running");
    ok(root.path(), &["goal", id, "--clear"]);
    assert_eq!(goal(), Value::Null);
    assert_ne!(json(root.path(), &["show", id, "--json"])["state"], "running");
    assert!(!run(root.path(), &["goal", id, "--clear"]).status.success());
}

#[test]
fn asking_on_the_side_and_branching_leave_the_original_alone() {
    let root = TempDir::new().unwrap();
    let id = &prepare(root.path());
    assert!(!run(root.path(), &["aside", id, "why"]).status.success(), "還沒有對話");
    ok(root.path(), &["send", id, "fix it"]);
    until("做完", || json(root.path(), &["show", id, "--json"])["state"] == "done");
    let record = root.path().join("claude/projects/x").join(format!("{id}.jsonl"));
    let before = fs::read_to_string(&record).unwrap();

    assert_eq!(json(root.path(), &["aside", id, "/why", "--json"]), "because it is short");
    let calls = fs::read_to_string(root.path().join("calls")).unwrap();
    // 沒有工具，也不跟著追原本的目標
    assert!(
        calls.contains("--no-session-persistence --tools  --strict-mcp-config -- This is a side question"),
        "{calls}"
    );
    assert!(calls.contains(r#"{"disableAllHooks":true}"#), "{calls}");

    let same = json(root.path(), &["branch", id, "--json"]);
    assert_eq!(
        (text(&same, "title"), &same["directory"]),
        ("talk (branch)".into(), &json(root.path(), &["show", id, "--json"])["directory"])
    );
    let moved = json(root.path(), &["branch", id, "--title", "other way", "--worktree", "try", "--json"]);
    assert!(Path::new(&text(&moved, "directory")).join("a.txt").is_file());
    assert_ne!(moved["directory"], same["directory"]);
    let copied = json(root.path(), &["show", &text(&moved, "id"), "--turns", "--json"]);
    assert_eq!(copied[0]["question"], "fix it");
    assert_eq!(fs::read_to_string(&record).unwrap(), before);
    assert_eq!(json(root.path(), &["list", "--json"]).as_array().unwrap().len(), 3);

    // 帶上未 commit 的改動：只能放到新分支
    fs::write(root.path().join("work/draft.txt"), "draft").unwrap();
    let carry = |branch: &str| run(root.path(), &["branch", id, "--worktree", branch, "--with-changes", "--json"]);
    let refused = carry("try");
    assert_eq!(refused.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("already exists"));
    let carried: Value = serde_json::from_slice(&carry("draft").stdout).unwrap();
    assert_eq!(fs::read_to_string(Path::new(&text(&carried, "directory")).join("draft.txt")).unwrap(), "draft");
    assert!(!Path::new(&text(&moved, "directory")).join("draft.txt").exists());
    assert!(!run(root.path(), &["branch", id, "--with-changes"]).status.success(), "需要新的 worktree");
}

/// agent 排的實機驗收被退回：原因要交到提出它的 session 手上
#[test]
fn the_reason_for_sending_back_a_device_test_reaches_the_session_that_queued_it() {
    let root = TempDir::new().unwrap();
    let id = &prepare(root.path());
    let added = command(root.path())
        .env("AGENT_MANAGEMENT_SESSION", id)
        .current_dir(root.path().join("work"))
        .args(["approval", "add", "acceptance:real-device", "--title", "Login", "--body", "sign in"])
        .args(["--target", "TestFlight 12", "--json"])
        .output()
        .unwrap();
    let card: Value = serde_json::from_slice(&added.stdout).unwrap();
    assert_eq!(card["session"], id.as_str(), "{card}");
    ok(root.path(), &["approval", "reject", &text(&card, "id"), "--reason", "crashes on launch"]);
    let log = root.path().join("claude/projects/x").join(format!("{id}.jsonl"));
    until("原因送到 session", || fs::read_to_string(&log).unwrap_or_default().contains("crashes on launch"));
}

/// 提問與驗收的結果都會讓提出的 session 接著做；它不在了可以新開一個
#[test]
fn answers_and_test_results_reach_the_session_that_asked() {
    let root = TempDir::new().unwrap();
    let id = &prepare(root.path());
    let propose = |arguments: &[&str]| {
        let added = command(root.path())
            .env("AGENT_MANAGEMENT_SESSION", id)
            .current_dir(root.path().join("work"))
            .args(["approval", "add"])
            .args(arguments)
            .args(["--title", "Cache", "--body", "where", "--json"])
            .output()
            .unwrap();
        assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stderr));
        text(&serde_json::from_slice(&added.stdout).unwrap(), "id")
    };
    let logs = root.path().join("claude/projects/x");
    let log = logs.join(format!("{id}.jsonl"));
    let heard = |words: &[&str]| {
        let said = fs::read_to_string(&log).unwrap_or_default();
        words.iter().all(|one| said.contains(one))
    };
    let choices = ["question", "--option", "Redis", "--option", "Memory", "--option", "Neither", "--multi"];
    let question = propose(&choices);
    let refused =
        command(root.path()).env("CLAUDECODE", "1").args(["approval", "answer", &question, "--pick", "1"]).output();
    assert_eq!(refused.unwrap().status.code(), Some(3), "agent 不能自己回答");
    ok(root.path(), &["approval", "answer", &question, "--pick", "1", "--pick", "3", "--comment", "for now"]);
    until("回答送到 session", || heard(&["- Redis", "- Neither", "Not chosen:", "- Memory", "for now"]));
    // 還在跑：排在這一輪後面
    let passed = propose(&["acceptance:web"]);
    ok(root.path(), &["approval", "approve", &passed, "--comment", "nice"]);
    until("通過送到 session", || heard(&["it passed", "nice"]));
    let parts = propose(&["acceptance:web", "--check", "Default::open it", "--check", "Off"]);
    let denied = command(root.path()).env("CLAUDECODE", "1").args(["approval", "check", &parts, "1", "pass"]).output();
    assert_eq!(denied.unwrap().status.code(), Some(3), "agent 不能自己標結果");
    ok(root.path(), &["approval", "check", &parts, "1", "pass"]);
    ok(root.path(), &["approval", "check", &parts, "2", "fail", "--comment", "stays on"]);
    ok(root.path(), &["approval", "approve", &parts]);
    until("分得出哪一項沒過", || heard(&["1. Default: Passed", "2. Off: Did not pass · stays on"]));
    ok(root.path(), &["approval", "pause", &propose(&["acceptance:web"]), "--reason", "no server yet"]);
    until("暫緩的原因送到", || heard(&["on hold", "no server yet"]));
    assert_eq!(json(root.path(), &["waiting", "--json"]).as_array().unwrap().len(), 0, "暫緩的不算等著使用者");
    let several = propose(&["question", "--item", "Sent?::Yes|No", "--item", "Who is away"]);
    ok(root.path(), &["approval", "answer", &several, "--ask", "which release"]);
    until("追問送到，提問還開著", || heard(&["the user asks", "which release"]));
    ok(root.path(), &["approval", "answer", &several, "--item", "1=No"]);
    until("沒回答的也說", || heard(&["1. Sent?: No", "2. Who is away: (not answered)"]));
    let broken = propose(&["acceptance:web"]);
    ok(root.path(), &["approval", "reject", &broken]);
    until("沒寫原因的退回也送到", || heard(&["did not pass", "no reason given"]));

    let (kept, continued) = (propose(&["acceptance:web"]), propose(&["acceptance:web"]));
    until("session 停下來", || run(root.path(), &["rm", id]).status.success());
    ok(root.path(), &["approval", "approve", &kept]);
    let sessions = || json(root.path(), &["list", "--json"]).as_array().unwrap().len();
    let before = sessions();
    ok(root.path(), &["approval", "approve", &continued, "--new-session"]);
    assert_eq!(sessions(), before + 1);
    until("新的 session 拿到結果與卡片的內容", || {
        let all = fs::read_dir(&logs).unwrap().filter_map(|one| fs::read_to_string(one.ok()?.path()).ok());
        all.into_iter().any(|said| said.contains(&continued) && said.contains("# Cache"))
    });
}
