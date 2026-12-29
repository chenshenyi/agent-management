//! session 之間派工、回報、等待：由 agent 執行的指令，用假的 claude 測。

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use tempfile::TempDir;

use super::talk::until;
use crate::end_to_end::{command, json, run};

/// 把收到的話寫進對話紀錄；`hold` 還在就不結束。互動模式不讀 stdin
const FAKE: &str = r#"#!/bin/sh
root=$(dirname "$0"); log="$root/claude/projects/x"; mkdir -p "$log"
case "$1" in --help) echo "--plugin-dir"; exit;; agents) echo '[]'; exit;; esac
printf '%s\n' "$*" >> "$root/calls"
previous=; id=; quiet=
for one in "$@"; do
  case "$previous" in --session-id|--resume) id=$one;; esac
  [ "$one" = --print ] && quiet=1
  previous=$one
done
if [ -n "$quiet" ]; then
  text=$(sed 's/"/\\"/g' | awk '{printf "%s\\n", $0}')
  printf '%s\n' '{"type":"user","message":{"content":"'"$text"'"}}' >> "$log/$id.jsonl"
fi
while [ -e "$root/hold" ]; do sleep 0.05; done
echo '{"type":"assistant","message":{"content":[{"type":"text","text":"did it"}],"stop_reason":"end_turn"}}' >> "$log/$id.jsonl"
echo '{"type":"result","result":"did it"}'
"#;

fn agent(root: &Path, session: &str) -> Command {
    let mut command = command(root);
    command.env("CLAUDECODE", "1").env("CLAUDE_CODE_SSE_PORT", "1").env("AGENT_MANAGEMENT_SESSION", session);
    command
}

fn parsed(output: &Output) -> Value {
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

fn id(value: &Value) -> String {
    value["id"].as_str().unwrap().to_owned()
}

fn prepare(root: &Path) -> String {
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    let fake = root.join("fake");
    fs::write(&fake, FAKE).unwrap();
    fs::set_permissions(&fake, Permissions::from_mode(0o755)).unwrap();
    assert!(run(root, &["config", "set", "claude.program", fake.to_str().unwrap()]).status.success());
    work.to_str().unwrap().to_owned()
}

#[test]
fn an_agent_hands_out_work_waits_for_it_and_gets_the_report() {
    let folder = TempDir::new().unwrap();
    let root = folder.path();
    let work = &prepare(root);
    let boss = id(&json(root, &["new", "--dir", work, "--title", "boss", "--json"]));
    // agent 不能自己放行
    let refused = agent(root, &boss).args(["config", "set", "agents.allow", "send"]).output().unwrap();
    assert_eq!(refused.status.code(), Some(3));
    assert!(run(root, &["config", "set", "agents.allow", "send", "wait"]).status.success());

    // 帶著 Claude Code 的環境變數開的，對話照樣存著、接得起來
    let made = parsed(&agent(root, &boss).args(["new", "fix it", "--dir", work, "--json"]).output().unwrap());
    let child = &id(&made);
    let done = json(root, &["wait", child, &boss, "--until", "done", "--for", "20s", "--json"]);
    assert_eq!((&done["id"], &done["state"], &done["last_reply"]), (&made["id"], &"done".into(), &"did it".into()));
    assert_eq!((&done["report_to"], &done["title"]), (&boss.as_str().into(), &"fix it".into()));
    let turns = json(root, &["show", child, "--turns", "--json"]);
    assert_eq!(turns[0]["from"], boss.as_str());
    let question = turns[0]["question"].as_str().unwrap();
    assert!(question.contains("send --to-parent") && question.ends_with("fix it"), "{question}");
    let calls = fs::read_to_string(root.join("calls")).unwrap();
    assert!(calls.contains("agent-management send:*)") && calls.contains("agent-management wait:*)"), "{calls}");

    // 回報：parent 收到，看得出是誰
    let told = parsed(&agent(root, child).args(["send", "--to-parent", "all green", "--json"]).output().unwrap());
    assert_eq!(told["id"], boss.as_str());
    json(root, &["wait", &boss, "--until", "done", "--for", "20s", "--json"]);
    assert_eq!(json(root, &["show", &boss, "--turns", "--json"])[0]["from"], child.as_str());
    // 使用者自己送的沒有寄件者
    assert!(run(root, &["send", child, "thanks"]).status.success());
    json(root, &["wait", child, "--for", "20s", "--json"]);
    assert_eq!(json(root, &["show", child, "--turns", "--json"])[1]["from"], Value::Null);

    let listed = |arguments: &[&str]| json(root, &[&["list", "--json"], arguments].concat()).as_array().unwrap().len();
    assert_eq!((listed(&["--state", "done"]), listed(&["--state", "running,idle"])), (2, 0));
    assert_eq!((listed(&["--dir", work]), listed(&["--dir", root.join("claude").to_str().unwrap()])), (2, 0));
    assert_eq!(run(root, &["list", "--state", "busy"]).status.code(), Some(3));

    assert!(run(root, &["rm", &boss]).status.success());
    let lost = agent(root, child).args(["send", "--to-parent", "hello"]).output().unwrap();
    assert_eq!(lost.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&lost.stderr).contains("gone"));
}

#[test]
fn a_message_to_a_session_in_a_terminal_is_kept_and_sent_when_it_ends() {
    let folder = TempDir::new().unwrap();
    let root = folder.path();
    let work = &prepare(root);
    let busy = &id(&json(root, &["new", "--dir", work, "--title", "busy", "--json"]));
    let hold = root.join("hold");
    fs::write(&hold, "").unwrap();
    let mut terminal = command(root).args(["attach", busy]).stdout(Stdio::null()).spawn().unwrap();
    let state = || json(root, &["show", busy, "--json"])["state"].clone();
    until("在終端機裡", || state() == "in_terminal");
    let late = json(root, &["send", busy, "are you done", "--json"]);
    assert_eq!(late["launch"], "queued");
    let waiting = run(root, &["wait", busy, "--for", "1s"]);
    assert_eq!(waiting.status.code(), Some(3), "還在終端機裡");
    fs::remove_file(&hold).unwrap();
    assert!(terminal.wait().unwrap().success());
    until("送到了", || state() == "done");
    let turns = json(root, &["show", busy, "--turns", "--json"]);
    assert!(turns[1]["question"] == "are you done", "{turns}");
    assert_eq!(json(root, &["queue", busy, "--json"])["queued"], Value::Array(Vec::new()));
}

/// 建一項待辦，回傳代號
fn note(root: &Path, session: &str, work: &str, arguments: &[&str]) -> String {
    let mut command = agent(root, session);
    id(&parsed(&command.args(["todo", "add"]).args(arguments).args(["--dir", work, "--json"]).output().unwrap()))
}

/// 待處理裡的待辦：代號、算不算進數字
fn overview(root: &Path) -> Vec<(String, bool)> {
    let all = json(root, &["waiting", "--json"]);
    let todos = all.as_array().unwrap().iter().filter(|one| one["kind"] == "todo");
    let mut found: Vec<_> = todos.map(|one| (id(one), one["muted"] == false)).collect();
    found.sort();
    found
}

#[test]
fn what_a_to_do_waits_for_is_listed_until_the_card_it_names_is_answered() {
    let folder = TempDir::new().unwrap();
    let root = folder.path();
    let work = &prepare(root);
    let author = &id(&json(root, &["new", "--dir", work, "--title", "author", "--json"]));
    let setting = note(root, author, work, &["change the setting", "--owner", "user"]);
    note(root, author, work, &["merge", "--wait", "others", "--what", "review", "--link", "https://x.test/1"]);
    let mut asking = agent(root, author);
    asking.args(["approval", "add", "question", "--title", "Which one?", "--body", "b", "--option", "a"]);
    let card = id(&parsed(&asking.args(["--option", "b", "--dir", work, "--json"]).output().unwrap()));
    let deciding = note(root, author, work, &["go on"]);
    let what = format!("answer {card}");
    assert!(run(root, &["todo", "set", &deciding, "--wait", "user", "--what", &what, "--dir", work]).status.success());

    let texts = |who: &str| -> Vec<String> {
        let all = json(root, &["todo", "list", "--waiting", who, "--json", "--dir", work]);
        all.as_array().unwrap().iter().map(|one| one["text"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(
        (texts("user"), texts("others")),
        (vec!["change the setting".into(), "go on".into()], vec!["merge".into()])
    );
    let mut both = vec![(setting.clone(), true), (deciding, false)];
    both.sort();
    assert_eq!(overview(root), both, "等卡片的不重複算");
    assert!(run(root, &["approval", "answer", &card, "--pick", "1"]).status.success());
    assert_eq!((texts("user"), overview(root)), (vec!["change the setting".to_owned()], vec![(setting, true)]));
}

#[test]
fn a_session_hears_that_the_user_has_done_its_to_do_once() {
    let folder = TempDir::new().unwrap();
    let root = folder.path();
    let work = &prepare(root);
    let author = &id(&json(root, &["new", "--dir", work, "--title", "author", "--json"]));
    let setting = &note(root, author, work, &["change the setting", "--owner", "user"]);
    let refused = agent(root, author).args(["todo", "done", setting, "--tell", "--dir", work]).output().unwrap();
    assert_eq!(refused.status.code(), Some(3));
    assert!(run(root, &["todo", "done", setting, "--tell", "--dir", work]).status.success());
    json(root, &["wait", author, "--for", "20s", "--json"]);
    let turns = json(root, &["show", author, "--turns", "--json"]);
    let question = turns[0]["question"].as_str().unwrap();
    assert!(question.contains("The user has done this: change the setting"), "{turns}");
    assert_eq!(overview(root), []);
    let again = run(root, &["todo", "done", setting, "--tell", "--dir", work]);
    assert_eq!(again.status.code(), Some(3), "只說一次");
}
