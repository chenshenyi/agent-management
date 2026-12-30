//! commit 連回那一問：假的 claude 把送來的訊息當成指令執行，像真的那樣寫對話紀錄與 `stream-json`。

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

use super::talk::until;
use crate::end_to_end::{json, run};
use crate::plugins::scan::commit;

/// 訊息是一段指令；它印出的東西就是工具的結果。`slow` 有秒數時做完指令後先不結束
const FAKE: &str = r#"#!/bin/sh
root=$(dirname "$0"); log="$root/claude/projects/x"; mkdir -p "$log"
case "$1" in --help) exit;; agents) echo '[]'; exit;; esac
previous=; id=
for one in "$@"; do
  case "$previous" in --session-id|--resume) id=$one;; esac
  previous=$one
done
prompt=$(cat)
echo '{"type":"user","message":{"content":"ask"},"timestamp":"'"$(date -u +%Y-%m-%dT%H:%M:%SZ)"'"}' >> "$log/$id.jsonl"
echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t","name":"Bash","input":{"command":"git commit"}}]}}'
out=$(sh -c "$prompt" 2>&1 | tr '\n\t"\\' '    ')
echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t","content":"'"$out"'"}]}}'
touch "$root/$id.ran"
sleep "$(cat "$root/slow-$id" 2>/dev/null || echo 0)"
echo '{"type":"result","result":"done"}'
"#;

const COMMIT: &str = "git -c user.name=t -c user.email=t@t commit --allow-empty";

fn git(directory: &Path, arguments: &[&str]) -> String {
    let mut command = Command::new("git");
    command.arg("-C").arg(directory).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(arguments);
    let output = command.output().unwrap();
    assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn hash(directory: &Path, name: &str) -> String {
    git(directory, &["rev-parse", name])
}

fn setup(root: &Path) {
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("a.txt"), "a").unwrap();
    commit(&work);
    let fake = root.join("fake");
    fs::write(&fake, FAKE).unwrap();
    fs::set_permissions(&fake, Permissions::from_mode(0o755)).unwrap();
    assert!(run(root, &["config", "set", "claude.program", fake.to_str().unwrap()]).status.success());
}

fn session(root: &Path, title: &str) -> String {
    let work = root.join("work");
    let made = json(root, &["new", "--dir", work.to_str().unwrap(), "--title", title, "--json"]);
    made["id"].as_str().unwrap().to_owned()
}

fn finished(root: &Path, id: &str) {
    until("做完", || json(root, &["show", id, "--json"])["state"] == "done");
}

fn send(root: &Path, id: &str, script: &str) {
    assert!(run(root, &["send", id, script]).status.success(), "{script}");
    finished(root, id);
}

fn traced(root: &Path, commit: &str) -> Value {
    json(root, &["git", "trace", commit, "--dir", root.join("work").to_str().unwrap(), "--json"])
}

/// 這個 commit 記在哪個 session 的第幾問
fn made(root: &Path, commit: &str) -> Option<(String, u64)> {
    let found = traced(root, commit);
    Some((found["session"].as_str()?.to_owned(), found["turn"].as_u64()?))
}

#[test]
fn commits_of_a_turn_are_linked_and_commits_made_by_hand_are_not() {
    let root = TempDir::new().unwrap();
    let (root, work) = (root.path(), root.path().join("work"));
    setup(root);
    let id = session(root, "talk");
    // 一輪裡好幾個 commit、換分支、中間有人手動 commit（輸出不會進到 agent 那邊）
    let script = format!(
        "{COMMIT} -m one && {COMMIT} -m hand >/dev/null && git rev-parse HEAD > ../hand && \
         git switch -q -c topic && {COMMIT} -m two && git switch -q main"
    );
    send(root, &id, &script);
    let turn = |number| Some((id.clone(), number));
    let hand = fs::read_to_string(root.join("hand")).unwrap();
    assert_eq!(made(root, "main~1"), turn(1));
    assert_eq!(made(root, "topic"), turn(1));
    assert_eq!(made(root, hand.trim()), None);
    // 原本就有的、只是印出來的不算
    send(root, &id, "git log --oneline");
    assert_eq!(made(root, "main~2"), None);
    assert_eq!(made(root, "topic"), turn(1));
    // amend 出來的是新的 commit
    send(root, &id, &format!("git switch -q topic && {COMMIT} --amend -m reworded"));
    assert_eq!(made(root, "topic"), turn(3));
    assert_eq!(traced(root, "topic")["title"], "talk");

    // 終端機裡自己做的
    git(&work, &["commit", "-q", "--allow-empty", "-m", "later"]);
    assert_eq!(made(root, "HEAD"), None);
}

#[test]
fn sessions_sharing_a_folder_only_claim_what_their_own_commands_printed() {
    let root = TempDir::new().unwrap();
    let (root, work) = (root.path(), root.path().join("work"));
    setup(root);
    let (first, second) = (session(root, "first"), session(root, "second"));
    fs::write(root.join(format!("slow-{first}")), "4").unwrap();
    assert!(run(root, &["send", &first, &format!("{COMMIT} -m first")]).status.success());
    until("第一個 commit", || root.join(format!("{first}.ran")).exists());
    let one = hash(&work, "HEAD");
    // 第二個在第一個還沒結束時做完
    send(root, &second, &format!("{COMMIT} -m second"));
    let two = hash(&work, "HEAD");
    finished(root, &first);
    assert_eq!(made(root, &one), Some((first.clone(), 1)));
    assert_eq!(made(root, &two), Some((second.clone(), 1)));

    // 兩邊都在指令輸出裡看到同一個新的 commit：分不出來。第二個開始前就有的仍算第一個的
    assert!(
        run(root, &["send", &first, &format!("{COMMIT} -m third; sleep 3; git log --oneline -2")]).status.success()
    );
    until("第三個", || git(&work, &["log", "-1", "--format=%s"]) == "third");
    send(root, &second, &format!("{COMMIT} -m fourth && git log --oneline -2"));
    finished(root, &first);
    assert_eq!(made(root, "HEAD"), None);
    assert_eq!(made(root, "HEAD~1"), Some((first, 2)));
}

#[test]
fn links_survive_stopping_removal_and_rebase_but_not_squash() {
    let root = TempDir::new().unwrap();
    let (root, work) = (root.path(), root.path().join("work"));
    setup(root);
    let id = session(root, "talk");
    // 做到一半按停止：停之前做的 commit 一樣記下
    fs::write(root.join(format!("slow-{id}")), "60").unwrap();
    git(&work, &["switch", "-q", "-c", "topic"]);
    let script = format!("echo b > b.txt && git add b.txt && {COMMIT} -m b");
    assert!(run(root, &["send", &id, &script]).status.success());
    until("指令做完", || root.join(format!("{id}.ran")).exists());
    assert!(run(root, &["stop", &id]).status.success());
    assert_eq!(made(root, "HEAD"), Some((id.clone(), 1)));
    let original = hash(&work, "HEAD");

    git(&work, &["switch", "-q", "main"]);
    git(&work, &["commit", "-q", "--allow-empty", "-m", "moved on"]);
    git(&work, &["rebase", "-q", "main", "topic"]);
    assert_ne!(hash(&work, "topic"), original);
    let found = traced(root, "topic");
    assert_eq!((found["turn"].as_u64(), found["rewritten"].as_bool()), (Some(1), Some(true)));

    // squash 之後改動的指紋不同，不顯示
    fs::write(work.join("c.txt"), "c").unwrap();
    git(&work, &["add", "c.txt"]);
    git(&work, &["commit", "-q", "-m", "c"]);
    git(&work, &["reset", "-q", "--soft", "main"]);
    git(&work, &["commit", "-q", "-m", "squashed"]);
    assert_eq!(traced(root, "topic"), Value::Null);

    assert!(run(root, &["rm", &id]).status.success());
    let removed = traced(root, &original);
    assert_eq!((removed["removed"].as_bool(), &removed["title"]), (Some(true), &Value::Null));
    let text = run(root, &["git", "trace", &original, "--dir", work.to_str().unwrap()]);
    assert!(String::from_utf8_lossy(&text.stdout).contains("removed session"));

    assert!(run(root, &["plugin", "disable", "commit-trace"]).status.success());
    let refused = run(root, &["git", "trace", &original, "--dir", work.to_str().unwrap()]);
    assert_eq!(refused.status.code(), Some(3));
}
