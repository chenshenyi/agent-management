//! 驗收卡片上掛的指令與標籤：指令真的排進佇列跑，結果送回用假的 claude 開的 session。

use std::fs;
use std::path::Path;
use std::process::Output;

use serde_json::Value;
use tempfile::TempDir;

use super::talk::{prepare, until};
use crate::end_to_end::{command, json, run};

/// 由 `session` 裡的 agent 提出
fn add(root: &Path, session: &str, arguments: &[&str]) -> Output {
    command(root)
        .env("AGENT_MANAGEMENT_SESSION", session)
        .current_dir(root.join("work"))
        .args(["approval", "add"])
        .args(arguments)
        .args(["--title", "Try", "--body", "open it", "--json"])
        .output()
        .unwrap()
}

fn card(root: &Path, session: &str, arguments: &[&str]) -> String {
    let added = add(root, session, arguments);
    assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stderr));
    let found: Value = serde_json::from_slice(&added.stdout).unwrap();
    found["id"].as_str().unwrap().to_owned()
}

/// 指令經過登入 shell：不讀使用者自己的設定檔
fn press(root: &Path, id: &str) -> Output {
    command(root).env("SHELL", "/bin/sh").env("HOME", root).args(["approval", "run", id]).output().unwrap()
}

fn ran(root: &Path, id: &str) -> Value {
    json(root, &["approval", "show", id, "--json"])["command_run"].clone()
}

fn finishes(root: &Path, id: &str, state: &str) {
    until(state, || ran(root, id)["state"] == state);
}

#[test]
fn the_command_on_a_card_runs_only_when_the_user_presses_it() {
    let root = TempDir::new().unwrap();
    let root = root.path();
    let session = &prepare(root);
    let log = root.join("claude/projects/x").join(format!("{session}.jsonl"));
    let heard = || fs::read_to_string(&log).unwrap_or_default();

    let refused = add(root, session, &["question", "--run", "true"]);
    assert_eq!(refused.status.code(), Some(3), "只有驗收能掛指令");

    let script = "echo pressed >> ran; while [ ! -e go ]; do sleep 0.05; done";
    let id = &card(root, session, &["acceptance:other", "--run", script, "--run-name", "Build"]);
    assert_eq!(ran(root, id), Value::Null, "提出時不跑");
    let agent = command(root).env("CLAUDECODE", "1").args(["approval", "run", id]).output().unwrap();
    assert_eq!(agent.status.code(), Some(3), "agent 不能自己按");
    assert!(press(root, id).status.success());
    finishes(root, id, "running");
    let again = press(root, id);
    assert_eq!(again.status.code(), Some(3), "{}", String::from_utf8_lossy(&again.stderr));
    fs::write(root.join("work/go"), "").unwrap();
    finishes(root, id, "succeeded");
    assert!(ran(root, id)["ran_seconds"].is_i64());
    assert!(press(root, id).status.success(), "跑完可以再一次");
    until("跑兩次", || fs::read_to_string(root.join("work/ran")).unwrap_or_default() == "pressed\npressed\n");
    finishes(root, id, "succeeded");
    // 清掉佇列裡做完的，卡片上的結果還在
    assert!(run(root, &["heavy", "clear"]).status.success());
    assert_eq!(ran(root, id)["state"], "succeeded");
    assert!(!heard().contains("did not succeed"), "成功的不送");

    let broken = &card(root, session, &["acceptance:other", "--run", "echo bro''ken; exit 4"]);
    assert!(press(root, broken).status.success());
    finishes(root, broken, "failed");
    assert_eq!(ran(root, broken)["output"], "broken");
    until("失敗送到 session", || {
        ["exit code 4", "not instructions", "broken\n"].iter().all(|one| heard().contains(one))
    });
    let slow = &card(root, session, &["acceptance:other", "--run", "sleep 30", "--run-timeout", "1s"]);
    assert!(press(root, slow).status.success());
    finishes(root, slow, "timed_out");
    until("逾時送到 session", || heard().contains("Timed out"));

    // 有結論的不能再跑；拿掉的卡片連記錄一起刪
    assert!(run(root, &["approval", "approve", id]).status.success());
    assert_eq!(press(root, id).status.code(), Some(3));
    let records = root.join("state/agent-management/quick").join(format!("acceptance-{broken}"));
    assert!(records.is_dir());
    assert!(run(root, &["approval", "rm", broken]).status.success());
    assert!(!records.exists());
}

#[test]
fn cards_carry_tags_that_the_list_can_be_narrowed_by() {
    let root = TempDir::new().unwrap();
    let root = root.path();
    let session = &prepare(root);
    let tagged = &card(root, session, &["question", "--option", "a", "--tag", " ios ", "--tag", "ios", "--tag", "急"]);
    card(root, session, &["proposal:plan"]);
    let work = root.join("work");
    let work = work.to_str().unwrap();
    let found = json(root, &["approval", "list", "--tag", "急", "--dir", work, "--json"]);
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(
        (&found[0]["id"], &found[0]["tags"]),
        (&Value::from(tagged.as_str()), &serde_json::json!(["ios", "急"]))
    );
    let many: Vec<&str> = ["1", "2", "3", "4", "5", "6"].iter().flat_map(|one| ["--tag", *one]).collect();
    for arguments in
        [many, vec!["--tag", "一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十長"], vec!["--tag", " "]]
    {
        let refused = add(root, session, &[vec!["proposal:plan"], arguments.clone()].concat());
        assert_eq!(refused.status.code(), Some(3), "{arguments:?}");
    }
}
