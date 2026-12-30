//! 吃資源指令的佇列：真的排、真的跑（指令是 shell 的小腳本）。

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use tempfile::TempDir;

use super::super::end_to_end::command;

/// 帶著它的是某個 session 裡的 agent
const SESSION_ENV: &str = "AGENT_MANAGEMENT_SESSION";
/// 佇列執行的指令帶著它
const TURN_ENV: &str = "AGENT_MANAGEMENT_HEAVY";

struct Stage(TempDir);

impl Stage {
    fn new() -> Self {
        let root = TempDir::new().unwrap();
        fs::create_dir_all(root.path().join("work")).unwrap();
        Self(root)
    }

    fn work(&self) -> PathBuf {
        self.0.path().join("work")
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = command(self.0.path());
        command
            .args(arguments)
            .current_dir(self.work())
            .env("SHELL", "/bin/sh")
            .env("MY_SECRET", "hunter2")
            .env_remove(SESSION_ENV);
        command
    }

    fn run(&self, arguments: &[&str]) -> Output {
        self.command(arguments).output().unwrap()
    }

    /// 要成功，回傳印出來的
    fn text(&self, arguments: &[&str]) -> String {
        let done = self.run(arguments);
        assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
        String::from_utf8(done.stdout).unwrap()
    }

    fn json(&self, arguments: &[&str]) -> Value {
        serde_json::from_str(&self.text(arguments)).unwrap()
    }

    /// 要失敗，回傳結束碼與原因
    fn failure(&self, arguments: &[&str]) -> (i32, String) {
        let done = self.run(arguments);
        assert!(!done.status.success(), "{arguments:?} should fail");
        (done.status.code().unwrap(), String::from_utf8(done.stderr).unwrap())
    }

    /// 只排不等，回傳代號
    fn queue(&self, script: &str) -> String {
        let made = self.json(&["heavy", "run", "--no-wait", "--json", "--", script]);
        made["id"].as_str().unwrap().to_owned()
    }

    /// 佔住位置，直到 `work/<name>` 出現或測試的資料夾刪掉（不留下空轉的行程）
    fn block(&self, name: &str) -> String {
        self.queue(&format!("while [ ! -e {name} ] && [ -d '{}' ]; do sleep 0.05; done", self.work().display()))
    }

    fn release(&self, name: &str) {
        fs::write(self.work().join(name), "").unwrap();
    }

    fn states(&self) -> Vec<String> {
        let found = self.json(&["heavy", "list", "--json"]);
        found["tasks"].as_array().unwrap().iter().map(|one| one["state"].as_str().unwrap().to_owned()).collect()
    }

    /// 輪到下一個要一點時間
    fn reach(&self, expected: &[&str]) {
        until(&format!("{expected:?}"), || self.states() == expected);
    }

    /// 照顧某個指令的行程
    fn keeper(&self, code: &str) -> String {
        let commands = self.0.path().join("state/agent-management/heavy/commands");
        let folder = fs::read_dir(commands).unwrap().flatten().map(|one| one.file_name().into_string().unwrap());
        let name = folder.into_iter().find(|one| one.ends_with(code)).unwrap();
        let found = Command::new("/usr/bin/pgrep").args(["-f", &format!("heavy keep {name}")]).output().unwrap();
        String::from_utf8(found.stdout).unwrap().trim().to_owned()
    }
}

fn until(what: &str, done: impl Fn() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(20), "never reached: {what}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn kill(signal: &str, process: &str) {
    assert!(Command::new("/bin/kill").args([signal, process]).status().unwrap().success());
}

#[test]
fn a_heavy_command_waits_for_its_turn_and_reports_its_result() {
    let stage = Stage::new();
    assert_eq!(stage.states(), [""; 0]);
    stage.text(&["heavy", "clear"]);
    let printed = stage.text(&["heavy", "run", "--", "printf", "%s|", "a b", "c'd"]);
    assert!(printed.starts_with("a b|c'd|\n"), "{printed}");
    // 讀輸入的指令不會卡住；一個參數照 shell 解讀，用呼叫的人的環境變數；失敗的不是 0
    assert!(stage.text(&["heavy", "run", "--", "cat; echo $MY_SECRET"]).starts_with("hunter2\n"));
    let path =
        stage.command(&["heavy", "run", "--", "echo $PATH"]).env("PATH", "/mine:/usr/bin:/bin").output().unwrap();
    assert!(String::from_utf8(path.stdout).unwrap().starts_with("/mine:/usr/bin:/bin\n"));
    let failed = stage.failure(&["heavy", "run", "--", "exit 7"]);
    assert!(failed.0 == 1 && failed.1.contains("exit code 7"), "{failed:?}");

    // 一次一個：時間到還沒輪到是 3，接著等同一個代號就好
    let first = stage.block("go");
    let (code, reason) = stage.failure(&["heavy", "run", "--for", "1s", "--", "echo second"]);
    assert!(code == 3 && reason.contains("do not queue it again"), "{code} {reason}");
    let second = reason.split_whitespace().next().unwrap().to_owned();
    assert_eq!(stage.states()[4..], ["running", "waiting"]);
    stage.release("go");
    stage.text(&["heavy", "wait", &first]);
    assert!(stage.text(&["heavy", "wait", &second]).starts_with("second\n"));

    // 環境變數不記在任何地方
    let home = stage.0.path().join("state/agent-management/heavy");
    let stored = Command::new("/usr/bin/grep").args(["-rl", "hunter2"]).arg(home).output().unwrap();
    let stored = String::from_utf8(stored.stdout).unwrap();
    assert!(stored.lines().all(|one| one.ends_with("output.log")), "{stored}");

    stage.text(&["heavy", "clear"]);
    let again = stage.block("never");
    assert!(stage.failure(&["heavy", "log", &first]).1.contains("No such command"));
    let waiting = stage.block("never");
    stage.text(&["heavy", "stop", &waiting]);
    stage.reach(&["running"]);
    stage.text(&["heavy", "stop", &again]);
    assert_eq!(stage.states(), ["stopped"]);
}

#[test]
fn a_command_inside_the_queue_does_not_wait_for_itself() {
    let stage = Stage::new();
    let program = env!("CARGO_BIN_EXE_agent-management");
    let nested = format!("'{program}' heavy run -- 'echo direct'; '{program}' heavy run --no-wait -- true");
    assert!(stage.text(&["heavy", "run", "--for", "20s", "--", &nested]).starts_with("direct\n"));
    assert_eq!(stage.states(), ["succeeded"]);
    // 帶著舊代號的（從佇列裡起的常駐程式）不佔位置了，照樣要排
    let late = stage.command(&["heavy", "run", "--", "true"]).env(TURN_ENV, "gone").status().unwrap();
    assert!(late.success());
    assert_eq!(stage.states(), ["succeeded", "succeeded"]);
}

/// 呼叫的程式等的是管線關閉，不是行程結束（agent 的工具就是這樣）
#[test]
fn only_queueing_does_not_keep_the_callers_pipe_open() {
    let stage = Stage::new();
    let script = format!("exec 9>&1; '{}' heavy run --no-wait -- 'sleep 30'", env!("CARGO_BIN_EXE_agent-management"));
    let known = stage.command(&[]);
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", &script]).current_dir(stage.work());
    shell.envs(known.get_envs().filter_map(|(name, value)| Some((name, value?))));
    let began = Instant::now();
    assert!(shell.output().unwrap().status.success());
    assert!(began.elapsed() < Duration::from_secs(15), "waited for the command");
    let code = stage.json(&["heavy", "list", "--json"])["tasks"][0]["id"].as_str().unwrap().to_owned();
    stage.text(&["heavy", "stop", &code]);
}

#[test]
fn many_at_once_run_one_by_one_and_in_order() {
    let stage = Stage::new();
    let gate = stage.block("go");
    for number in 0..3 {
        stage.queue(&format!("echo {number} >> order"));
    }
    let script = "mkdir busy || echo overlap >> order; sleep 0.05; rmdir busy; echo x >> order";
    thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| stage.queue(script));
        }
    });
    stage.release("go");
    stage.text(&["heavy", "wait", &gate]);
    stage.reach(&["succeeded"; 10]);
    assert_eq!(fs::read_to_string(stage.work().join("order")).unwrap(), "0\n1\n2\nx\nx\nx\nx\nx\nx\n");
}

#[test]
fn the_queue_can_be_paused_widened_and_loses_what_a_stopped_session_queued() {
    let stage = Stage::new();
    assert_eq!(stage.failure(&["heavy", "parallel", "0"]).0, 3);
    stage.block("never");
    let place = stage.work();
    let session = stage.json(&["new", place.to_str().unwrap(), "--json"])["id"].as_str().unwrap().to_owned();
    let heavy = ["heavy", "run", "--no-wait", "--", "sleep 60"];
    assert!(stage.command(&heavy).env(SESSION_ENV, &session).status().unwrap().success());
    stage.reach(&["running", "waiting"]);
    // 已經在等的也馬上算數
    stage.text(&["heavy", "parallel", "2"]);
    stage.reach(&["running", "running"]);
    stage.text(&["stop", &session]);
    assert_eq!(stage.states(), ["running", "stopped"], "別人排的照跑");

    stage.text(&["heavy", "pause"]);
    stage.block("never");
    let (code, reason) = stage.failure(&["heavy", "run", "--for", "1s", "--", "true"]);
    assert!(code == 3 && reason.contains("queue is paused"), "{code} {reason}");
    assert_eq!(stage.states()[2..], ["waiting", "waiting"]);
    stage.text(&["heavy", "stop", reason.split_whitespace().next().unwrap()]);
    stage.text(&["heavy", "pause", "--off"]);
    stage.reach(&["running", "stopped", "running"]);
}

#[test]
fn a_command_outlives_its_caller_but_not_its_keeper() {
    let stage = Stage::new();
    // 工具逾時會結束排它的那個行程與它的子行程
    let mut caller = stage.command(&["heavy", "run", "--", "sleep 1; echo survived"]).spawn().unwrap();
    until("queued", || !stage.states().is_empty());
    let code = stage.json(&["heavy", "list", "--json"])["tasks"][0]["id"].as_str().unwrap().to_owned();
    let parent = Command::new("/bin/ps").args(["-o", "ppid=", "-p", &stage.keeper(&code)]).output().unwrap();
    assert_ne!(String::from_utf8(parent.stdout).unwrap().trim(), caller.id().to_string());
    caller.kill().unwrap();
    caller.wait().unwrap();
    assert!(stage.text(&["heavy", "wait", &code]).starts_with("survived\n"));

    // 照顧它的不見了（例：重新開機）：說中斷，位置讓給下一個
    let lost = stage.block("never");
    stage.queue("true");
    stage.reach(&["succeeded", "running", "waiting"]);
    kill("-KILL", &stage.keeper(&lost));
    stage.reach(&["succeeded", "interrupted", "succeeded"]);
    let ended = stage.failure(&["heavy", "wait", &lost]);
    assert!(ended.0 == 1 && ended.1.contains("Interrupted"), "{ended:?}");
}

#[test]
fn stopping_ends_everything_the_command_started() {
    let stage = Stage::new();
    let code = stage.queue("sleep 61 & echo $! > child; wait");
    until("child", || fs::read_to_string(stage.work().join("child")).is_ok_and(|text| text.ends_with('\n')));
    let child = fs::read_to_string(stage.work().join("child")).unwrap().trim().to_owned();
    kill("-0", &child);
    stage.text(&["heavy", "stop", &code]);
    let left = Command::new("/bin/kill").args(["-0", &child]).output().unwrap();
    assert!(!left.status.success(), "the child is still running");
}

#[test]
fn a_queued_quick_command_counts_its_timeout_from_its_turn() {
    let stage = Stage::new();
    let first = stage.block("go");
    let add = |arguments: &[&str]| {
        let all = [&["quick", "add", "--queue", "--json", "--background"], arguments].concat();
        stage.json(&all)["id"].as_str().unwrap().to_owned()
    };
    let slow = add(&["echo began; sleep 30", "--timeout", "2s"]);
    let gone = add(&["echo never"]);
    let of = |id: &str| stage.json(&["quick", "log", id, "--json"])["state"].as_str().unwrap().to_owned();
    let reaches = |id: &str, wanted: &str| until(wanted, || of(id) == wanted);
    stage.text(&["quick", "run", &slow]);
    stage.reach(&["running", "waiting"]);
    stage.text(&["quick", "run", &gone]);
    stage.reach(&["running", "waiting", "waiting"]);
    // 等的時間比逾時久也不算逾時；還沒輪到就停掉的，佇列裡也不留
    thread::sleep(Duration::from_millis(2500));
    assert_eq!((of(&slow), of(&gone)), ("waiting".to_owned(), "waiting".to_owned()));
    stage.text(&["quick", "stop", &gone]);
    assert_eq!(of(&gone), "stopped");
    assert_eq!(stage.states(), ["running", "waiting"]);

    stage.release("go");
    stage.text(&["heavy", "wait", &first]);
    reaches(&slow, "running");
    reaches(&slow, "timed_out");
    assert!(stage.text(&["quick", "log", &slow]).starts_with("began\n"));
    assert_eq!(stage.states(), ["succeeded", "timed_out"]);

    // 從佇列那邊停也一樣
    stage.text(&["quick", "run", &slow]);
    stage.reach(&["succeeded", "timed_out", "running"]);
    let listed = stage.json(&["heavy", "list", "--json"]);
    stage.text(&["heavy", "stop", listed["tasks"][2]["id"].as_str().unwrap()]);
    reaches(&slow, "stopped");

    // 不能排隊就不跑，不會偷偷直接跑
    stage.text(&["extension", "disable", "heavy"]);
    assert_eq!(stage.failure(&["quick", "run", &gone]).0, 3);
}

#[test]
fn a_timeout_counts_from_its_turn_and_is_not_the_same_as_stopping() {
    let stage = Stage::new();
    let gate = stage.block("go");
    let slow = ["heavy", "run", "--no-wait", "--json", "--timeout", "2s", "--", "sleep 61 & echo $! > child; wait"];
    let code = stage.json(&slow)["id"].as_str().unwrap().to_owned();
    // 等的時間比逾時久也不算
    thread::sleep(Duration::from_millis(2500));
    assert_eq!(stage.states(), ["running", "waiting"]);
    stage.release("go");
    stage.text(&["heavy", "wait", &gate]);
    let ended = stage.failure(&["heavy", "wait", &code]);
    assert!(ended.0 == 1 && ended.1.contains("Timed out"), "{ended:?}");
    let child = fs::read_to_string(stage.work().join("child")).unwrap().trim().to_owned();
    assert!(!Command::new("/bin/kill").args(["-0", &child]).output().unwrap().status.success());
    let found = stage.json(&["heavy", "list", "--json"]);
    let one = &found["tasks"][1];
    assert_eq!(one["state"], "timed_out");
    assert!(one["waited_seconds"].as_i64().unwrap() >= 2 && one["ran_seconds"].as_i64().unwrap() >= 1, "{one}");
    assert!(stage.text(&["heavy", "list"]).contains("Timed out · waited 0:0"));

    // 佇列裡面的直接跑，沒有人幫它計時
    let program = env!("CARGO_BIN_EXE_agent-management");
    let nested = format!("'{program}' heavy run --timeout 1s -- true");
    let refused = stage.failure(&["heavy", "run", "--for", "20s", "--", &nested]);
    assert!(refused.0 == 1, "{refused:?}");
}
