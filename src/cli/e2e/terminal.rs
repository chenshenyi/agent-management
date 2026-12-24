//! 在終端機接手之後回到本程式：直接關掉視窗、按「在這裡接手」、只是看看，都要馬上能接著用。
//! claude 是假的腳本，會寫對話紀錄；關視窗用對整組行程送 SIGHUP 代替。

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::Duration;

use tempfile::TempDir;

use super::end_to_end::{command, json, run};

/// 互動時：第一句話是 `work` 就停在做到一半，`done` 就回覆完等著，`leave` 就像在信任提示選了離開，沒有就什麼都不寫。
/// 收到 HUP 或 TERM 後過一下才結束，跟真的一樣
const CLAUDE: &str = r#"#!/bin/sh
case "$1" in agents) echo '[]'; exit 0;; --help|--version) exit 0;; esac
id=""; before=""; print=""; last=""
for one in "$@"; do
  case "$before" in --session-id|--resume) id="$one";; esac
  case "$one" in -p|--print) print=1;; esac
  before="$one"; last="$one"
done
log="$CLAUDE_CONFIG_DIR/projects/x/$id.jsonl"; mkdir -p "$CLAUDE_CONFIG_DIR/projects/x"
ask() { printf '{"type":"user","message":{"content":"%s"}}\n' "$1" >> "$log"; }
reply() { printf '{"type":"assistant","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"ok"}]}}\n' >> "$log"; }
if [ -n "$print" ]; then ask "$(cat)"; reply; echo '{"type":"result","is_error":false,"result":"ok"}'; exit 0; fi
trap 'sleep 0.4; rm -f "$log.alive"; exit 0' HUP TERM
touch "$log.alive"
case "$last" in work) ask work;; done) ask "done"; reply;; leave) rm -f "$log.alive"; exit 0;; esac
while :; do sleep 0.05; done
"#;

struct Stage {
    root: TempDir,
    id: String,
}

impl Stage {
    fn new() -> Self {
        let root = TempDir::new().unwrap();
        let program = root.path().join("claude-fake");
        fs::write(&program, CLAUDE).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let folder = root.path().join("work");
        fs::create_dir_all(&folder).unwrap();
        let program = program.to_str().unwrap();
        assert!(run(root.path(), &["config", "set", "claude.program", program]).status.success());
        let made = json(root.path(), &["new", "--dir", folder.to_str().unwrap(), "--title", "t", "--json"]);
        let id = made["id"].as_str().unwrap().to_owned();
        Self { root, id }
    }

    fn pending(&self) -> PathBuf {
        self.root.path().join("data/agent-management/sessions").join(&self.id).join("pending.txt")
    }

    fn alive(&self) -> PathBuf {
        self.root.path().join("claude/projects/x").join(format!("{}.jsonl.alive", self.id))
    }

    fn state(&self) -> String {
        json(self.root.path(), &["show", &self.id, "--json"])["state"].as_str().unwrap().to_owned()
    }

    /// 開終端機，等 claude 起來
    fn open(&self, prompt: &str) -> Child {
        if !prompt.is_empty() {
            fs::write(self.pending(), prompt).unwrap();
        }
        let mut attach = command(self.root.path());
        attach.args(["attach", &self.id]).process_group(0).stdin(Stdio::null()).stdout(Stdio::null());
        let child = attach.spawn().unwrap();
        for _ in 0..200 {
            if self.alive().exists() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        // 等它把這一輪寫進紀錄
        thread::sleep(Duration::from_millis(200));
        child
    }

    /// 送出去要馬上成功，而且真的做完
    fn send(&self) {
        let sent = run(self.root.path(), &["send", &self.id, "next"]);
        assert!(sent.status.success(), "{}", String::from_utf8_lossy(&sent.stderr));
        for _ in 0..200 {
            if self.state() == "done" {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("the message was not handled: {}", self.state());
    }
}

#[test]
fn closing_the_window_leaves_the_session_ready() {
    for (prompt, expected) in [("done", "done"), ("work", "interrupted"), ("", "idle")] {
        let stage = Stage::new();
        let mut attach = stage.open(prompt);
        let group = format!("-{}", attach.id());
        assert!(Command::new("/bin/kill").args(["-s", "HUP", "--", &group]).status().unwrap().success());
        while stage.state() == "in_terminal" {
            thread::sleep(Duration::from_millis(20));
        }
        // 鎖放開時 claude 已經結束、那句話不會再送一次、狀態說得出停在哪裡
        assert!(!stage.alive().exists(), "{prompt}: claude is still there");
        assert!(!stage.pending().exists(), "{prompt}");
        assert_eq!(stage.state(), expected);
        stage.send();
        attach.wait().unwrap();
    }
}

/// 在 Claude Code 的信任提示按了 Enter（預設是離開）：說清楚任務還在，下次開終端機再帶一次。本來就沒有任務的不說
#[test]
fn leaving_before_the_conversation_starts_keeps_the_task_and_says_so() {
    let stage = Stage::new();
    let attach = || {
        let output = command(stage.root.path()).args(["attach", &stage.id]).stdin(Stdio::null()).output().unwrap();
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    fs::write(stage.pending(), "leave").unwrap();
    for _ in 0..2 {
        let said = attach();
        assert!(said.contains("The task was not sent"), "{said}");
        assert_eq!(fs::read_to_string(stage.pending()).unwrap(), "leave");
    }
    // 視窗關掉、從這裡結束的不是它自己離開，不說
    fs::write(stage.pending(), "wait").unwrap();
    let mut open = command(stage.root.path());
    let open = open.args(["attach", &stage.id]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let child = open.spawn().unwrap();
    for _ in 0..200 {
        if stage.alive().exists() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(run(stage.root.path(), &["stop", &stage.id]).status.success());
    let ended = child.wait_with_output().unwrap();
    assert!(!String::from_utf8_lossy(&ended.stderr).contains("The task was not sent"));
}

#[test]
fn stop_ends_the_terminal_and_a_cut_off_turn_can_continue() {
    let stage = Stage::new();
    let mut attach = stage.open("work");
    let root = stage.root.path();
    // 開著的時候不能從這裡送
    assert!(!run(root, &["send", &stage.id, "next"]).status.success());
    let stopped = run(root, &["stop", &stage.id]);
    assert!(stopped.status.success(), "{}", String::from_utf8_lossy(&stopped.stderr));
    attach.wait().unwrap();
    assert_eq!(stage.state(), "interrupted");
    let access = root.join("data/agent-management/sessions").join(&stage.id).join("access.txt");
    fs::write(&access, "/tmp").unwrap();
    assert!(run(root, &["continue", &stage.id]).status.success());
    assert_eq!(fs::read_to_string(&access).unwrap(), "/tmp", "附件的權限留著");
    for _ in 0..200 {
        if stage.state() == "done" {
            assert!(!run(root, &["continue", &stage.id]).status.success(), "做完了就沒有東西要接著做");
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("it did not continue: {}", stage.state());
}

/// 剛送出就被停掉：claude 還沒把任務寫進對話，接著做要重送原本的任務，標題、附件權限與排隊的都不能弄丟
#[test]
fn a_task_stopped_before_it_was_recorded_is_sent_again() {
    let stage = Stage::new();
    let root = stage.root.path();
    let data = root.join("data/agent-management/sessions").join(&stage.id);
    fs::write(data.join("prompt.txt"), "the original task").unwrap();
    fs::write(data.join("access.txt"), "/tmp").unwrap();
    fs::write(data.join("queue.json"), r#"[{"prompt":"later","attachments":[]}]"#).unwrap();
    assert_eq!(stage.state(), "interrupted");
    assert!(run(root, &["continue", &stage.id]).status.success());
    let log = root.join("claude/projects/x").join(format!("{}.jsonl", stage.id));
    for _ in 0..200 {
        let text = fs::read_to_string(&log).unwrap_or_default();
        if stage.state() == "done" && text.contains("later") {
            let (first, second) = (text.find("the original task"), text.find("later"));
            assert!(first.is_some() && first < second, "{text}");
            assert_eq!(json(root, &["show", &stage.id, "--json"])["title"], "t");
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("it did not finish: {}", stage.state());
}

/// 在終端機接手過：排著的先暫停，送新的、那一輪做完都不會帶出來；確認之後才照新的順序送
#[test]
fn the_queue_waits_for_confirmation_after_a_takeover() {
    let stage = Stage::new();
    let root = stage.root.path();
    let queue = root.join("data/agent-management/sessions").join(&stage.id).join("queue.json");
    fs::write(&queue, r#"[{"prompt":"first"},{"prompt":"second"}]"#).unwrap();
    let mut attach = stage.open("done");
    assert!(!run(root, &["queue", &stage.id, "--run"]).status.success(), "still in the terminal");
    assert!(run(root, &["stop", &stage.id]).status.success());
    attach.wait().unwrap();
    let held = || json(root, &["queue", &stage.id, "--json"]);
    assert_eq!(held()["held"], true);
    let log = root.join("claude/projects/x").join(format!("{}.jsonl", stage.id));
    let text = || fs::read_to_string(&log).unwrap_or_default();
    stage.send();
    for _ in 0..200 {
        if text().contains("next") && stage.state() == "done" {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(text().contains("next") && !text().contains("first") && !text().contains("second"), "{}", text());
    assert_eq!((held()["held"].clone(), held()["queued"].as_array().unwrap().len()), (true.into(), 2));
    assert!(run(root, &["queue", &stage.id, "--move", "2", "--before", "1", "--run"]).status.success());
    for _ in 0..200 {
        if text().contains("first") && stage.state() == "done" {
            assert!(text().find("second") < text().find("first"), "{}", text());
            assert_eq!(held()["held"], false);
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("the queue was not sent: {}", text());
}
