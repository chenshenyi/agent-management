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

    fn queued(&self) -> (Vec<String>, bool) {
        let found = json(self.root.path(), &["queue", &self.id, "--json"]);
        let prompts = found["queued"].as_array().unwrap().iter().map(|one| one["prompt"].as_str().unwrap().to_owned());
        (prompts.collect(), found["held"] == true)
    }

    /// 終端機要帶的那一則：在佇列最前面，暫停中
    fn hand(&self, prompt: &str) {
        let data = self.pending().with_file_name("queue.json");
        let existing = fs::read(&data).map_or_else(|_| Vec::new(), |found| serde_json::from_slice(&found).unwrap());
        let mut queue: Vec<serde_json::Value> = existing;
        queue.insert(0, serde_json::json!({ "prompt": prompt }));
        fs::write(data, serde_json::to_vec(&queue).unwrap()).unwrap();
        fs::write(self.pending().with_file_name("queue.held"), "").unwrap();
        fs::write(self.pending(), prompt).unwrap();
    }

    /// 在前景跑 `attach` 到結束，回傳它說的
    fn attach(&self) -> String {
        let output = command(self.root.path()).args(["attach", &self.id]).stdin(Stdio::null()).output().unwrap();
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    /// 對話紀錄裡使用者說的話
    fn said(&self) -> Vec<String> {
        let text = fs::read_to_string(self.alive().with_extension("")).unwrap_or_default();
        let entries = text.lines().map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap());
        entries
            .filter(|one| one["type"] == "user")
            .map(|one| one["message"]["content"].as_str().unwrap().to_owned())
            .collect()
    }

    fn wait_for(&self, done: impl Fn() -> bool) {
        for _ in 0..200 {
            if done() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("{}: {:?} {:?}", self.state(), self.queued(), self.said());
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
            self.hand(prompt);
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
        assert_eq!(stage.queued(), (Vec::new(), false), "{prompt}");
        assert_eq!(stage.state(), expected);
        stage.send();
        attach.wait().unwrap();
    }
}

/// 在 Claude Code 的信任提示按了 Enter（預設是離開）：說清楚任務還在，下次開終端機再帶一次。本來就沒有任務的不說
#[test]
fn leaving_before_the_conversation_starts_keeps_the_task_and_says_so() {
    let stage = Stage::new();
    // 舊版只寫這個檔
    fs::write(stage.pending(), "leave").unwrap();
    for _ in 0..2 {
        let said = stage.attach();
        assert!(said.contains("The task was not sent"), "{said}");
        assert_eq!(fs::read_to_string(stage.pending()).unwrap(), "leave");
        assert_eq!(stage.queued(), (vec!["leave".to_owned()], true));
    }
    // 視窗關掉、從這裡結束的不是它自己離開，不說
    stage.hand("wait");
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
    // 開著的時候送的排著，拿掉就不會在結束後送出去
    assert_eq!(json(root, &["send", &stage.id, "next", "--json"])["launch"], "queued");
    assert!(run(root, &["queue", &stage.id, "--remove", "2"]).status.success());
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

/// 已經有對話的 session，終端機沒收到那一則就關了：留在佇列，之後送別的也不會掉，確認之後只送一次
#[test]
fn a_task_the_terminal_did_not_take_stays_in_the_queue() {
    let stage = Stage::new();
    let root = stage.root.path();
    stage.send();
    stage.hand("leave");
    assert!(stage.attach().contains("The task was not sent"));
    assert_eq!(stage.queued(), (vec!["leave".to_owned()], true));
    assert!(run(root, &["send", &stage.id, "another"]).status.success());
    stage.wait_for(|| stage.said() == ["next", "another"] && stage.state() == "done");
    assert_eq!(stage.queued(), (vec!["leave".to_owned()], true));
    assert!(run(root, &["queue", &stage.id, "--run"]).status.success());
    stage.wait_for(|| stage.said() == ["next", "another", "leave"] && stage.state() == "done");
    assert_eq!(stage.queued(), (Vec::new(), false));
    // 拿掉的不會再帶上
    stage.hand("done");
    assert!(run(root, &["queue", &stage.id, "--remove", "1"]).status.success());
    let mut attach = stage.open("");
    assert!(run(root, &["stop", &stage.id]).status.success());
    attach.wait().unwrap();
    assert_eq!(stage.said().len(), 3);
}

/// 送到了：佇列空了也不再暫停，之後執行中排的照樣自己送出
#[test]
fn a_delivered_task_does_not_leave_the_queue_on_hold() {
    let stage = Stage::new();
    let root = stage.root.path();
    let mut attach = stage.open("done");
    assert!(run(root, &["stop", &stage.id]).status.success());
    attach.wait().unwrap();
    assert_eq!((stage.said(), stage.queued()), (vec!["done".to_owned()], (Vec::new(), false)));
    fs::write(stage.pending().with_file_name("queue.json"), r#"[{"prompt":"later"}]"#).unwrap();
    assert!(run(root, &["send", &stage.id, "next"]).status.success());
    stage.wait_for(|| stage.said().len() == 3 && stage.state() == "done");
    assert_eq!(stage.said(), ["done", "later", "next"]);
}

/// 被拒絕的動作要到終端機確認：請 claude 再試一次的那句不進佇列；沒送到時提醒還在，使用者留著的那則也還在
#[test]
fn denied_actions_are_retried_in_the_terminal_without_touching_the_queue() {
    let stage = Stage::new();
    let root = stage.root.path();
    assert!(run(root, &["config", "set", "claude.when_denied", "terminal"]).status.success());
    let exit = root.join("state/agent-management/sessions").join(&stage.id).join("exit.json");
    stage.hand("mine");
    fs::write(&exit, r#"{"code":0,"denied":["leave"]}"#).unwrap();
    let program = root.join("claude-fake");
    let working = fs::read_to_string(&program).unwrap();
    // 信任提示選了離開
    fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
    stage.attach();
    assert_eq!(stage.state(), "needs_approval");
    assert_eq!(stage.queued(), (vec!["mine".to_owned()], true));
    fs::write(&program, working.replace("case \"$last\" in", "case \"$last\" in *'- leave'*) ask retried; reply;;"))
        .unwrap();
    let mut attach = stage.open("");
    assert!(run(root, &["stop", &stage.id]).status.success());
    attach.wait().unwrap();
    assert_eq!((stage.said(), stage.state()), (vec!["retried".to_owned()], "done".to_owned()));
    assert_eq!(stage.queued(), (vec!["mine".to_owned()], true));
}

/// hook 擋下的不算需要確認：不開終端機，`show` 看得到；跟需要確認的混在一起時分開寫
#[test]
fn what_a_hook_blocked_is_told_apart_from_what_needs_permission() {
    let stage = Stage::new();
    let root = stage.root.path();
    assert!(run(root, &["config", "set", "claude.when_denied", "terminal"]).status.success());
    let program = root.join("claude-fake");
    let fake = fs::read_to_string(&program).unwrap();
    let called = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"Bash","input":{"command":"git push"}}]}}"#;
    let refused = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"hook: no pushing"}]},"tool_result_meta":[{"id":"a","permission_decision":{"source":"hook","hook_framing":{"lead":"hook: "}}}]}"#;
    let hooked = r#"{"tool_name":"Bash","tool_use_id":"a","tool_input":{"command":"git push"}}"#;
    let other = r#"{"tool_name":"Bash","tool_use_id":"b","tool_input":{"command":"touch x"}}"#;
    let answer = |denials: &str| {
        let result = format!(r#"{{"type":"result","result":"ok","permission_denials":[{denials}]}}"#);
        let printed = format!("cat <<'END'\n{called}\n{refused}\n{result}\nEND\nexit 0; fi");
        fs::write(
            &program,
            fake.replace(r#"echo '{"type":"result","is_error":false,"result":"ok"}'; exit 0; fi"#, &printed),
        )
        .unwrap();
    };
    let shown = || String::from_utf8(run(root, &["show", &stage.id]).stdout).unwrap();

    answer(hooked);
    assert!(run(root, &["send", &stage.id, "push it"]).status.success());
    stage.wait_for(|| stage.state() == "done");
    let found = shown();
    assert!(found.contains("hook blocked 1 action") && found.contains("Bash: git push"), "{found}");
    assert!(found.contains("no pushing") && !found.contains("View in terminal"), "{found}");

    assert!(run(root, &["config", "set", "claude.when_denied", "notice"]).status.success());
    answer(&format!("{hooked},{other}"));
    assert!(run(root, &["send", &stage.id, "push it again"]).status.success());
    stage.wait_for(|| stage.state() == "needs_approval");
    let mixed = shown();
    let (asked, blocked) = mixed.split_once("hook blocked").unwrap();
    assert!(asked.contains("Bash: touch x") && !asked.contains("git push"), "{mixed}");
    assert!(blocked.contains("Bash: git push") && !blocked.contains("touch x"), "{mixed}");
}
