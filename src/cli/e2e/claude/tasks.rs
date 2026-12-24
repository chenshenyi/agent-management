//! 看背景任務的內容：指令與它的輸出、subagent 的交代與回覆，做完之後也看得到。用假的 claude，照實測的事件格式輸出。

use std::fs::{self, File, Permissions};
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::Path;
use std::process::Output;
use std::thread;
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;

use crate::end_to_end::{command, json, run};

/// 開始兩個任務；`finish` 出現後指令做完，`exit` 出現後整個結束（subagent 沒有結尾）
const FAKE: &str = r#"#!/bin/sh
case "$1" in --help) exit;; agents) echo '[]'; exit;; esac
cat > /dev/null
here="$(dirname "$0")"
cat <<'EOF'
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"make test \\\n  --all","run_in_background":true}}]}}
{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b1","task_type":"local_bash","description":"Run tests","start_time":1798087764690}]}
{"type":"system","subtype":"task_started","task_id":"b1","tool_use_id":"t1","description":"Run tests","task_type":"local_bash"}
{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b1","task_type":"local_bash","description":"Run tests","start_time":1798087764690},{"task_id":"a1","task_type":"local_agent","description":"Look around","start_time":1798087764690}]}
{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"t2","description":"Look around","task_type":"local_agent","prompt":"Find the bug"}
{"type":"system","subtype":"task_progress","task_id":"a1","description":"Reading main.rs"}
EOF
while [ -d "$here" ] && [ ! -e "$here/finish" ]; do sleep 0.05; done
echo '{"type":"system","subtype":"task_notification","task_id":"b1","status":"failed"}'
while [ -d "$here" ] && [ ! -e "$here/exit" ]; do sleep 0.05; done
echo '{"type":"result","result":"done"}'
"#;

fn seen(root: &Path, arguments: &[&str]) -> Output {
    command(root).env("CLAUDE_CODE_TMPDIR", root.join("tmp")).args(arguments).output().unwrap()
}

/// 等到 `ready` 為止的 `tasks <id> <task> --json`
fn wait(root: &Path, id: &str, task: &str, ready: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    for _ in 0..200 {
        let output = seen(root, &["tasks", id, task, "--json"]);
        last = serde_json::from_slice(&output.stdout).unwrap_or_default();
        if ready(&last) {
            return last;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("{task}: {last}");
}

#[test]
fn a_background_task_shows_what_it_was_told_and_what_it_has_so_far() {
    let held = TempDir::new().unwrap();
    let root = held.path();
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    let fake = root.join("fake");
    fs::write(&fake, FAKE).unwrap();
    fs::set_permissions(&fake, Permissions::from_mode(0o755)).unwrap();
    assert!(run(root, &["config", "set", "claude.program", fake.to_str().unwrap()]).status.success());
    let made = json(root, &["new", "Go", "--dir", work.to_str().unwrap(), "--json"]);
    let id = made["id"].as_str().unwrap();

    let running = |one: &Value| one["state"] == "running";
    let before = wait(root, id, "b1", running);
    assert_eq!((&before["content"], &before["cut"]), (&Value::Null, &Value::Bool(false)), "還沒有輸出檔");

    let owner = fs::metadata(root).unwrap().uid();
    let tasks = root.join(format!("tmp/claude-{owner}/-work/{id}/tasks"));
    fs::create_dir_all(&tasks).unwrap();
    let output = tasks.join("b1.output");
    fs::write(&output, "\u{1b}[32mone\u{1b}[0m\n").unwrap();
    let first = wait(root, id, "b1", running);
    assert_eq!((&first["instructions"], &first["content"]), (&"make test \\\n  --all".into(), &"one".into()));
    File::options().append(true).open(&output).unwrap().write_all(b"two\n").unwrap();
    assert_eq!(wait(root, id, "b1", running)["content"], "one\ntwo");

    // subagent 的對話：只有文字
    let agents = root.join(format!("claude/projects/-work/{id}/subagents"));
    fs::create_dir_all(&agents).unwrap();
    let lines = concat!(
        r#"{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"text","text":"Found it"}]}}"#,
        "\n",
        r#"{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"tool_use","id":"x","name":"Read","input":{}}]}}"#,
        "\n"
    );
    fs::write(agents.join("agent-a1.jsonl"), lines).unwrap();
    let agent = wait(root, id, "a1", |one| one["doing"] == "Reading main.rs");
    assert_eq!((&agent["kind"], &agent["instructions"]), (&"agent".into(), &"Find the bug".into()));
    assert_eq!(agent["content"], "Found it");

    fs::write(root.join("finish"), "").unwrap();
    assert_eq!(wait(root, id, "b1", |one| one["state"] == "failed")["content"], "one\ntwo");

    // 很長的輸出只有結尾
    fs::write(&output, "0123456789\n".repeat(100_000)).unwrap();
    let long = wait(root, id, "b1", |_| true);
    assert_eq!(long["cut"], true);
    assert!(long["content"].as_str().unwrap().len() <= 64 * 1024);

    // 整個結束之後還看得到；沒有寫結尾的說不在跑了，輸出檔不見了也說明
    fs::write(root.join("exit"), "").unwrap();
    assert_eq!(wait(root, id, "a1", |one| one["state"] == "gone")["content"], "Found it");
    fs::remove_file(&output).unwrap();
    let text = String::from_utf8(seen(root, &["tasks", id, "b1"]).stdout).unwrap();
    assert_eq!(text, "Run tests  Failed\n\nCommand\nmake test \\\n  --all\n\nOutput\n(The output file is not there)\n");
    let unknown = seen(root, &["tasks", id, "nope"]);
    assert_eq!(unknown.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("not in the latest background run"));
}
