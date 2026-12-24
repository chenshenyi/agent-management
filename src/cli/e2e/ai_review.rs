//! AI review 的端到端測試，claude 是假的：找到的先是建議，留下的才送得出去。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json as value};
use tempfile::TempDir;

use super::end_to_end::{command, json, run};
use super::review::Hub;

fn git(directory: &Path, arguments: &[&str]) {
    let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
    assert!(Command::new("git").arg("-C").arg(directory).args(who).args(arguments).status().unwrap().success());
}

fn finding(path: &str, line: usize, code: &str, severity: &str, body: &str) -> Value {
    value!({ "path": path, "line": line, "last": line, "code": code, "severity": severity, "body": body })
}

/// 假的 claude：收到的字存在 `asked`，參數存在 `flags`，它那裡的 `a.rs` 存在 `seen`，回答 `answer` 的內容。回傳它的路徑
fn fake_claude(root: &Path) -> String {
    let (claude, at) = (root.join("claude-fake"), root.display().to_string());
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in --help) echo ' --json-schema --setting-sources '; exit 0;; agents) echo '[]'; exit 0;; esac\n\
         printf '%s\\n' \"$@\" > '{at}/flags'\ncat a.rs > '{at}/seen'\ncat > '{at}/asked'\n\
         [ -f '{at}/slow' ] && sleep 60\ncat '{at}/answer'\n"
    );
    fs::write(&claude, script).unwrap();
    assert!(Command::new("chmod").arg("+x").arg(&claude).status().unwrap().success());
    claude.to_str().unwrap().to_owned()
}

fn answer(root: &Path, findings: &[Value]) {
    let result = value!({ "type": "result", "is_error": false, "structured_output": { "findings": findings } });
    fs::write(root.join("answer"), result.to_string()).unwrap();
}

/// 一個 repo 與假的 claude
struct Setup {
    root: TempDir,
    work: PathBuf,
}

impl Setup {
    fn new() -> Self {
        let root = TempDir::new().unwrap();
        let work = root.path().join("shop");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("a.rs"), "one\ntwo\nthree\n").unwrap();
        git(&work, &["init", "-q", "-b", "main"]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "first"]);
        let claude = fake_claude(root.path());
        let made = Self { root, work };
        assert!(made.run(&["config", "set", "claude.program", &claude]).0);
        made
    }

    fn file(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    fn run(&self, arguments: &[&str]) -> (bool, String) {
        let output = run(self.root.path(), arguments);
        let text = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8(text).unwrap())
    }

    fn comment(&self, arguments: &[&str]) -> (bool, String) {
        self.run(&[&["comment"], arguments, &["--dir", self.work.to_str().unwrap()]].concat())
    }

    fn answers(&self, findings: &[Value]) {
        answer(self.root.path(), findings);
    }

    fn list(&self) -> Vec<Value> {
        let all = json(self.root.path(), &["comment", "list", "--dir", self.work.to_str().unwrap(), "--json"]);
        all.as_array().unwrap().clone()
    }
}

#[test]
fn suggestions_are_placed_and_only_the_kept_ones_are_sent() {
    let setup = Setup::new();
    fs::write(setup.work.join("a.rs"), "one\ntwo\nthree\nfour\n").unwrap();
    fs::write(setup.work.join("new.rs"), "fresh\n").unwrap();
    // 比管線的緩衝區長：假的 claude 印完參數才讀
    fs::write(setup.work.join("long.txt"), "long line of text\n".repeat(8000)).unwrap();
    setup.answers(&[
        finding("new.rs", 1, "fresh", "low", "Minor"),
        finding("a.rs", 1, "four", "high", "Off by one"),
        finding("a.rs", 2, "not there", "medium", "Somewhere here"),
        finding("elsewhere.rs", 7, "x", "low", "Outside"),
    ]);
    let (done, text) = setup.comment(&["ai", "run", "bugs", "--level", "low"]);
    assert!(done && text.contains("found 4 problems") && text.contains("elsewhere.rs:7 Outside"), "{text}");

    let asked = fs::read_to_string(setup.file("asked")).unwrap();
    assert!(asked.len() > 64 * 1024 && asked.contains("+four") && asked.contains("+fresh"));
    let flags = fs::read_to_string(setup.file("flags")).unwrap();
    for wanted in ["Read,Grep,Glob", "dontAsk", "--safe-mode", "--no-session-persistence", "--strict-mcp-config"] {
        assert!(flags.lines().any(|line| line == wanted), "{wanted}: {flags}");
    }

    let all = setup.list();
    let placed: Vec<(&str, i64)> =
        all.iter().map(|one| (one["path"].as_str().unwrap(), one["line"].as_i64().unwrap())).collect();
    assert_eq!(placed, [("a.rs", 4), ("a.rs", 2), ("new.rs", 1)]);
    assert!(all.iter().all(|one| one["state"] == "suggested" && one["topic"] == "bugs"), "{all:?}");
    assert!(all[1]["body"].as_str().unwrap().contains("may be off"));
    let waiting = json(setup.root.path(), &["waiting", "--json"]);
    assert_eq!((&waiting[0]["kind"], &waiting[0]["title"]), (&"ai_review".into(), &"The AI found 3 problems".into()));

    // 還沒留下的送不出去
    let (sent, reason) = setup.comment(&["send"]);
    assert!(!sent && reason.contains("no comments to send"), "{reason}");
    assert!(setup.comment(&["accept", all[0]["id"].as_str().unwrap()]).0);
    assert!(setup.comment(&["send"]).0);
    let told = (0..200).any(|_| {
        thread::sleep(Duration::from_millis(50));
        fs::read_to_string(setup.file("asked")).is_ok_and(|message| message.contains("Off by one"))
    });
    let message = fs::read_to_string(setup.file("asked")).unwrap();
    assert!(told && !message.contains("Minor") && !message.contains("Somewhere"), "{message}");

    // 同一種再看一次：沒決定的換掉，送出的留著；別種的不動
    setup.answers(&[finding("a.rs", 4, "four", "low", "Leaks")]);
    assert!(setup.comment(&["ai", "run", "security"]).0);
    setup.answers(&[]);
    let (_, clean) = setup.comment(&["ai", "run", "bugs"]);
    assert!(clean.contains("found no problems"), "{clean}");
    let left: Vec<(String, String)> =
        setup.list().iter().map(|one| (one["body"].to_string(), one["state"].to_string())).collect();
    let pair = |body: &str, state: &str| (format!("\"{body}\""), format!("\"{state}\""));
    assert_eq!(left, [pair("Off by one", "sent"), pair("Leaks", "suggested")]);
    assert!(setup.comment(&["dismiss"]).0 && setup.list().len() == 1);
    assert!(!setup.comment(&["dismiss"]).0);

    // 資料夾不在了就沒辦法決定，也不再列出來
    setup.answers(&[finding("a.rs", 4, "four", "low", "Late")]);
    assert!(setup.comment(&["ai", "run", "bugs"]).0);
    let listed = || json(setup.root.path(), &["waiting", "--json"]).to_string().contains("ai_review");
    assert!(listed());
    fs::remove_dir_all(&setup.work).unwrap();
    assert!(!listed());
}

#[test]
fn a_failed_review_says_why_and_keeps_what_was_there() {
    let setup = Setup::new();
    let (started, refused) = setup.comment(&["ai", "start", "bugs"]);
    assert!(!started && refused.contains("There are no changes to review"), "{refused}");
    fs::write(setup.work.join("a.rs"), "two\n").unwrap();
    setup.answers(&[finding("a.rs", 1, "two", "low", "First")]);
    assert!(setup.comment(&["ai", "run", "bugs"]).0);
    for (answer, wanted) in [
        (
            r#"{"type":"result","is_error":true,"api_error_status":429,"result":"You've hit your limit"}"#,
            "hit your limit",
        ),
        ("nonsense", "did not answer in the form"),
    ] {
        fs::write(setup.file("answer"), answer).unwrap();
        let (done, reason) = setup.comment(&["ai", "run", "bugs"]);
        assert!(!done && reason.contains(wanted), "{answer}: {reason}");
    }
    assert_eq!(setup.list().len(), 1);
}

/// 等到背景那一次的狀態是 `wanted`
fn wait_for(setup: &Setup, wanted: &str) -> Value {
    let mut last = Value::Null;
    for _ in 0..200 {
        last = json(setup.root.path(), &["comment", "ai", "status", "--dir", setup.work.to_str().unwrap(), "--json"]);
        if last["state"] == wanted {
            return last;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("{wanted}: {last}");
}

#[test]
fn a_background_review_can_be_stopped_and_looks_at_the_branch_of_the_mr() {
    let setup = Setup::new();
    // release 與 main 不同：MR 是併進 release 的，只看從那裡以來的
    let remote = setup.file("remote.git");
    git(setup.root.path(), &["init", "-q", "--bare", remote.to_str().unwrap()]);
    git(&setup.work, &["remote", "add", "origin", remote.to_str().unwrap()]);
    git(&setup.work, &["checkout", "-q", "-b", "release"]);
    fs::write(setup.work.join("released.rs"), "released\n").unwrap();
    git(&setup.work, &["add", "."]);
    git(&setup.work, &["commit", "-q", "-m", "release"]);
    git(&setup.work, &["checkout", "-q", "-b", "feat"]);
    fs::write(setup.work.join("feature.rs"), "feature\n").unwrap();
    git(&setup.work, &["add", "."]);
    git(&setup.work, &["commit", "-q", "-m", "feature"]);
    git(&setup.work, &["push", "-q", "origin", "main", "release", "feat"]);
    // 還沒 commit 的不在 MR 裡
    fs::write(setup.work.join("local.rs"), "local\n").unwrap();

    setup.answers(&[finding("feature.rs", 1, "feature", "high", "Broken")]);
    fs::write(setup.file("slow"), "").unwrap();
    assert!(setup.comment(&["ai", "start", "bugs", "--base", "release"]).0);
    wait_for(&setup, "running");
    let (again, busy) = setup.comment(&["ai", "start", "bugs"]);
    assert!(!again && busy.contains("has not finished"), "{busy}");
    assert!(setup.comment(&["ai", "stop"]).0);
    wait_for(&setup, "stopped");
    assert_eq!(setup.list(), Vec::<Value>::new());

    // 使用者的 shell 設定改掉 XDG 位置，結果也不能存到那裡去；它印的東西不算結果
    fs::remove_file(setup.file("slow")).unwrap();
    let profile = setup.file("profile");
    fs::create_dir_all(&profile).unwrap();
    fs::write(
        profile.join(".zshenv"),
        format!("echo hello\nexport XDG_CONFIG_HOME='{0}' XDG_DATA_HOME='{0}'\n", profile.display()),
    )
    .unwrap();
    let started = command(setup.root.path())
        .args(["comment", "ai", "start", "bugs", "--base", "release", "--dir", setup.work.to_str().unwrap()])
        .envs([("SHELL", Path::new("/bin/zsh")), ("ZDOTDIR", &profile)])
        .status();
    assert!(started.unwrap().success());
    let done = wait_for(&setup, "succeeded");
    let said = done["message"].as_str().unwrap();
    assert_eq!(said, "The AI found 1 problem in the changes since release");
    let asked = fs::read_to_string(setup.file("asked")).unwrap();
    assert!(asked.contains("+feature") && !asked.contains("+released") && !asked.contains("+local"), "{asked}");
    assert_eq!(setup.list()[0]["path"], "feature.rs");
    let (wrong, reason) = setup.comment(&["ai", "run", "bugs", "--base", "nowhere"]);
    assert!(!wrong && reason.contains("There is no branch nowhere here"), "{reason}");
}

/// 別人的 MR：看的是抓下來的那一版，不是工作目錄；建議跟著 MR
#[test]
fn the_mr_of_someone_else_is_reviewed_as_it_was_fetched() {
    let hub = Hub::new();
    let root = hub.work.parent().unwrap().to_path_buf();
    let read = |name: &str| fs::read_to_string(root.join(name)).unwrap_or_default();
    hub.answer(7, &hub.others(), &value!({}), &value!({}));
    assert!(run(&root, &["config", "set", "claude.program", &fake_claude(&root)]).status.success());
    let ai = |verb: &str| hub.json(&["comment", "ai", verb, "--mr", "7"]);
    assert!(hub.refused(&["comment", "ai", "run", "bugs", "--mr", "7"]).contains("not open here"));
    hub.json(&["review", "open", "7"]);
    assert!(hub.refused(&["comment", "ai", "run", "bugs", "--mr", "7", "--base", "main"]).contains("cannot be used"));

    answer(&root, &[finding("a.rs", 1, "new 2", "high", "Slower"), finding("new.rs", 2, "line 2", "low", "Rename")]);
    let calls = hub.calls();
    let said = hub.json(&["comment", "ai", "run", "bugs", "--mr", "7"]);
    assert_eq!(said["message"], "The AI found 2 problems in the changes of MR #7");
    assert_eq!(hub.calls(), calls, "the fetched version is enough");
    let (asked, flags) = (read("asked"), read("flags"));
    assert!(asked.contains("+new 28") && !asked.contains("mine") && !asked.contains("new 15"), "{asked}");
    assert!(read("seen").starts_with("line 1\nnew 2\n"), "{}", read("seen"));
    // 別人寫的專案設定不能用：裡面的 `env` 可以把請求送到別處
    assert!(flags.contains("--safe-mode\n") && flags.contains("--setting-sources\nuser\n"), "{flags}");
    // 寫出來給它讀的用完就刪，工作目錄不動
    let left = fs::read_dir(root.join("cache/agent-management")).unwrap().flatten();
    assert_eq!(left.filter(|one| one.file_name().to_string_lossy().starts_with("ai-review")).count(), 0);
    assert_eq!(fs::read_to_string(hub.work.join("a.rs")).unwrap(), "mine\n");

    let found = hub.json(&["comment", "list", "--mr", "7"]);
    assert_eq!((&found[0]["line"], &found[0]["state"]), (&2.into(), &"suggested".into()));
    assert_eq!(hub.json(&["comment", "list"]), value!([]));
    let waiting = || {
        let all = hub.json(&["waiting"]);
        all.as_array().unwrap().iter().filter(|one| one["kind"] == "ai_review").count()
    };
    assert_eq!(waiting(), 1);
    // 沒留下的不會跟著 review 送出去
    hub.json(&["comment", "accept", found[0]["id"].as_str().unwrap(), "--mr", "7"]);
    hub.json(&["review", "submit", "7"]);
    let states: Vec<Value> = hub
        .json(&["comment", "list", "--mr", "7"])
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one["state"].clone())
        .collect();
    assert_eq!(states, ["sent", "suggested"]);

    // 在背景跑到一半關掉 MR：停下來，記錄與待處理都不留
    fs::write(root.join("slow"), "").unwrap();
    hub.json(&["comment", "ai", "start", "security", "--mr", "7"]);
    assert_eq!(ai("status")["state"], "running");
    assert_eq!(hub.json(&["comment", "ai", "status"]), Value::Null, "not the one of the folder");
    hub.json(&["review", "close", "7"]);
    assert_eq!(waiting(), 0);
    // 在 worktree 裡打開著的 MR 還在跑時，那個 worktree 不能移除
    let made = hub.json(&["worktree", "add", hub.work.to_str().unwrap(), "side"]);
    let side = made["path"].as_str().unwrap();
    hub.json(&["review", "open", "7", "--dir", side]);
    hub.json(&["comment", "ai", "start", "security", "--mr", "7", "--dir", side]);
    assert!(hub.refused(&["worktree", "rm", side, "--apply"]).contains("AI review is still running"));
    hub.json(&["comment", "ai", "stop", "--mr", "7", "--dir", side]);
    hub.json(&["review", "close", "7", "--dir", side]);
    hub.json(&["worktree", "rm", side, "--apply"]);
    hub.json(&["review", "open", "7"]);
    assert_eq!((ai("status"), waiting()), (Value::Null, 1));
}
