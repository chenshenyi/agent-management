//! 排進 pueue 的端到端測試。`pueue` 是假的腳本：命令列與 JSON 照 v4.0.5 的原始碼寫，每次被呼叫時順便推進佇列。

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;

use super::end_to_end::command;

/// 帶著它的是某個 session 裡的 agent
const SESSION_ENV: &str = "AGENT_MANAGEMENT_SESSION";

const FAKE: &str = r#"#!/usr/bin/python3 -I
import fcntl, json, os, signal, subprocess, sys
from datetime import datetime
home = os.environ["FAKE_PUEUE"]
args = sys.argv[1:]
def path(name): return os.path.join(home, name)
def now(): return datetime.now().astimezone().isoformat()
def value(flag, default=None): return args[args.index(flag) + 1] if flag in args else default
if os.path.basename(sys.argv[0]) == "pueued":
    open(path("up"), "w").close(); sys.exit(0)
if args == ["--version"]:
    print("pueue 4.0.5"); sys.exit(0)
if not os.path.exists(path("up")):
    print("Failed to connect to the daemon", file=sys.stderr); sys.exit(1)
lock = open(path("lock"), "w"); fcntl.flock(lock, fcntl.LOCK_EX)
try: state = json.load(open(path("state")))
except FileNotFoundError: state = {"tasks": {}, "groups": {"default": {"status": "Running", "parallel_tasks": 1}}, "pids": {}}
tasks, groups = state["tasks"], state["groups"]
def end(task, result):
    began = task["status"]["Running"]
    task["status"] = {"Done": {**began, "end": now(), "result": result}}
def tick():
    for number, task in tasks.items():
        if "Running" in task["status"] and os.path.exists(path(number + ".code")):
            code = int(open(path(number + ".code")).read() or 1)
            end(task, "Success" if code == 0 else {"Failed": code})
    for number, task in sorted(tasks.items(), key=lambda one: int(one[0])):
        group = groups[task["group"]]
        busy = sum("Running" in one["status"] for one in tasks.values() if one["group"] == task["group"])
        if "Queued" not in task["status"] or group["status"] != "Running" or busy >= group["parallel_tasks"]: continue
        log = open(path(number + ".log"), "w"); code = path(number + ".code")
        script = 'sh -c "$1"; echo $? > "$2.part"; mv "$2.part" "$2"'
        env = {**task["envs"], "PUEUE_GROUP": task["group"]}
        child = subprocess.Popen(["/bin/sh", "-c", script, "sh", task["command"], code], cwd=task["path"], env=env,
            stdin=subprocess.PIPE, stdout=log, stderr=log, start_new_session=True)
        state["pids"][number] = child.pid
        task["status"] = {"Running": {**task["status"]["Queued"], "start": now()}}
def fail(text): print(text, file=sys.stderr); sys.exit(1)
tick()
verb = args[0]
if verb == "status": print(json.dumps({"tasks": tasks, "groups": groups}))
elif verb == "group":
    if args[2] in groups: fail("already exists")
    groups[args[2]] = {"status": "Running", "parallel_tasks": int(value("--parallel"))}
elif verb == "add":
    if value("--group") not in groups: fail("no such group")
    text = " ".join(args[args.index("--") + 1:]); number = str(max(map(int, tasks), default=-1) + 1)
    if os.path.exists(path(number + ".code")): os.remove(path(number + ".code"))
    tasks[number] = {"id": int(number), "created_at": now(), "original_command": text, "command": text,
        "path": os.path.realpath(value("--working-directory")), "envs": dict(os.environ), "group": value("--group"),
        "dependencies": [], "priority": 0, "label": value("--label"), "status": {"Queued": {"enqueued_at": now()}}}
elif verb == "remove":
    for number in args[1:]:
        if "Running" in tasks[number]["status"]: fail("The command failed for tasks: " + number)
        del tasks[number]
elif verb == "kill":
    if "Running" not in tasks[args[1]]["status"]: fail("The command failed for tasks: " + args[1])
    os.killpg(state["pids"][args[1]], signal.SIGKILL); end(tasks[args[1]], "Killed")
elif verb == "log":
    text = open(path(args[1] + ".log")).read().splitlines()[-int(value("--lines")):]
    print(json.dumps({args[1]: {"task": {**tasks[args[1]], "envs": {}}, "output": "\n".join(text)}}))
elif verb == "pause": groups[value("--group")]["status"] = "Paused"
elif verb == "start": groups[value("--group")]["status"] = "Running"
elif verb == "parallel": groups[value("--group")]["parallel_tasks"] = int(args[1])
else: fail("unknown " + verb)
tick()
json.dump(state, open(path("state.part"), "w")); os.replace(path("state.part"), path("state"))
"#;

struct Stage(TempDir);

impl Stage {
    fn new() -> Self {
        let root = TempDir::new().unwrap();
        for name in ["bin", "fake", "work"] {
            fs::create_dir_all(root.path().join(name)).unwrap();
        }
        for name in ["pueue", "pueued"] {
            let file = root.path().join("bin").join(name);
            fs::write(&file, FAKE).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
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
            .env("PATH", format!("{}:/usr/bin:/bin", self.0.path().join("bin").display()))
            .env("FAKE_PUEUE", self.0.path().join("fake"))
            .env("SHELL", "/bin/sh")
            .env("MY_SECRET", "hunter2")
            .env_remove("PUEUE_GROUP")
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

    /// 佔住位置，直到 `work/<name>` 出現或測試的資料夾刪掉（不留下空轉的行程）；回傳代號
    fn block(&self, name: &str) -> String {
        let script = format!("while [ ! -e {name} ] && [ -d '{}' ]; do sleep 0.05; done", self.work().display());
        let made = self.json(&["pueue", "run", "--no-wait", "--json", "--", &script]);
        made["id"].as_str().unwrap().to_owned()
    }

    fn release(&self, name: &str) {
        fs::write(self.work().join(name), "").unwrap();
    }

    fn states(&self) -> Vec<String> {
        let found = self.json(&["pueue", "list", "--json"]);
        found["tasks"].as_array().unwrap().iter().map(|one| one["state"].as_str().unwrap().to_owned()).collect()
    }

    fn until(&self, arguments: &[&str], done: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..100 {
            let found = self.json(arguments);
            if done(&found) {
                return found;
            }
            thread::sleep(Duration::from_millis(100));
        }
        panic!("{arguments:?}: {}", self.text(arguments));
    }
}

fn removed(root: &Path) {
    fs::remove_dir_all(root.join("bin")).unwrap();
}

#[test]
fn a_heavy_command_waits_for_its_turn_and_reports_its_result() {
    let stage = Stage::new();
    // 只裝了、還沒啟動：看清單不會啟動它，第一個指令才會
    assert_eq!(stage.json(&["pueue", "list", "--json"])["running"], false);
    let printed = stage.text(&["pueue", "run", "--", "printf", "%s|", "a b", "c'd"]);
    assert!(printed.starts_with("a b|c'd|\n"), "{printed}");
    // 讀輸入的指令不會卡住；一個參數照 shell 解讀；失敗的不是 0
    assert!(stage.text(&["pueue", "run", "--", "cat; echo done"]).starts_with("done\n"));
    let failed = stage.failure(&["pueue", "run", "--", "exit 7"]);
    assert!(failed.0 == 1 && failed.1.contains("exit code 7"), "{failed:?}");

    // 一次一個：時間到還沒輪到是 3，接著等同一個代號就好
    let first = stage.block("go");
    let (code, reason) = stage.failure(&["pueue", "run", "--for", "1s", "--", "echo second"]);
    assert!(code == 3 && reason.contains("do not queue it again"), "{code} {reason}");
    let second = reason.split_whitespace().next().unwrap().to_owned();
    assert_eq!(stage.states()[3..], ["running", "waiting"]);
    stage.release("go");
    stage.text(&["pueue", "wait", &first]);
    assert!(stage.text(&["pueue", "wait", &second]).starts_with("second\n"));
    assert!(!stage.text(&["pueue", "list", "--json"]).contains("hunter2"));

    // pueue 的編號清掉後會重複使用，代號不會認錯
    stage.text(&["pueue", "clear"]);
    let again = stage.block("never");
    assert!(stage.failure(&["pueue", "log", &first]).1.contains("No such command"));
    let waiting = stage.block("never");
    stage.text(&["pueue", "stop", &waiting]);
    stage.text(&["pueue", "stop", &again]);
    assert_eq!(stage.states(), ["stopped"]);

    // 在佇列裡又排隊會永遠等自己：直接執行
    let inside = stage.command(&["pueue", "run", "--", "echo direct"]).env("PUEUE_GROUP", "agent-management").output();
    assert_eq!(String::from_utf8(inside.unwrap().stdout).unwrap(), "direct\n");
}

#[test]
fn the_queue_can_be_paused_widened_and_loses_what_a_stopped_session_queued() {
    let stage = Stage::new();
    assert_eq!(stage.failure(&["pueue", "parallel", "0"]).0, 3);
    stage.text(&["pueue", "parallel", "2"]);
    stage.block("never");
    let place = stage.work();
    let session = stage.json(&["new", place.to_str().unwrap(), "--json"])["id"].as_str().unwrap().to_owned();
    let heavy = ["pueue", "run", "--no-wait", "--", "sleep 60"];
    assert!(stage.command(&heavy).env(SESSION_ENV, &session).status().unwrap().success());
    assert_eq!(stage.states(), ["running", "running"]);
    stage.text(&["stop", &session]);
    assert_eq!(stage.states(), ["running", "stopped"], "別人排的照跑");

    stage.text(&["pueue", "pause"]);
    stage.block("never");
    assert_eq!(stage.states()[2], "waiting");
    let (code, reason) = stage.failure(&["pueue", "run", "--for", "1s", "--", "true"]);
    assert!(code == 3 && reason.contains("queue is paused"), "{code} {reason}");
    stage.text(&["pueue", "stop", reason.split_whitespace().next().unwrap()]);
    stage.text(&["pueue", "pause", "--off"]);
    assert_eq!(stage.states()[2], "running");
    stage.text(&["pueue", "parallel", "1"]);

    removed(stage.0.path());
    let missing = stage.failure(&["pueue", "run", "--", "true"]);
    assert!(missing.0 == 3 && missing.1.contains("brew install pueue"), "{missing:?}");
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
    for id in [&slow, &gone] {
        stage.text(&["quick", "run", id]);
    }
    let reaches = |id: &str, wanted: &str| {
        stage.until(&["quick", "log", id, "--json"], |found| found["state"] == wanted);
    };
    // 等的時間比逾時久也不算逾時；還沒輪到就停掉的，佇列裡也不留
    reaches(&slow, "waiting");
    reaches(&gone, "waiting");
    thread::sleep(Duration::from_millis(2500));
    reaches(&slow, "waiting");
    assert_eq!(stage.states(), ["running", "waiting", "waiting"]);
    stage.text(&["quick", "stop", &gone]);
    reaches(&gone, "stopped");
    assert_eq!(stage.states(), ["running", "waiting"]);

    stage.release("go");
    stage.text(&["pueue", "wait", &first]);
    reaches(&slow, "running");
    reaches(&slow, "timed_out");
    assert!(stage.text(&["quick", "log", &slow]).starts_with("began\n"));
    assert_eq!(stage.states(), ["succeeded", "stopped"]);

    // 不能排隊就不跑，不會偷偷直接跑
    removed(stage.0.path());
    assert!(stage.failure(&["quick", "run", &gone]).1.contains("not installed"));
}
