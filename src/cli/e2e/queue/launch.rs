//! 視窗關著時也跑的排程：放 `LaunchAgent` 一定要先核可，改過就不算數。家目錄是暫存的，`launchctl` 是假的腳本，不碰真的。

use std::env;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

use super::super::end_to_end::command;

struct Stage {
    root: TempDir,
}

impl Stage {
    fn new() -> Self {
        let root = TempDir::new().unwrap();
        for folder in ["home", "bin", "work"] {
            fs::create_dir_all(root.path().join(folder)).unwrap();
        }
        let fake = root.path().join("bin/launchctl");
        let text = "#!/bin/sh\ncd \"$(dirname \"$0\")\"\necho \"$1\" >> asked\n\
                    case \"$1\" in\nbootout) [ -e loaded ] || exit 3; rm loaded;;\n\
                    bootstrap) [ -e broken ] || [ -e loaded ] && { echo 'Bootstrap failed: 5' >&2; exit 5; }; touch loaded;;\nesac\n";
        fs::write(&fake, text).unwrap();
        fs::set_permissions(&fake, Permissions::from_mode(0o755)).unwrap();
        Self { root }
    }

    fn call(&self, arguments: &[&str]) -> Output {
        let path = format!("{}:{}", self.root.path().join("bin").display(), env::var("PATH").unwrap());
        let mut made = command(self.root.path());
        made.env("HOME", self.root.path().join("home")).env("PATH", path);
        made.current_dir(self.root.path().join("work")).args(arguments).output().unwrap()
    }

    fn json(&self, arguments: &[&str]) -> Value {
        let done = self.call(&[arguments, &["--json"]].concat());
        assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
        serde_json::from_slice(&done.stdout).unwrap_or_default()
    }

    fn refused(&self, arguments: &[&str]) -> String {
        let done = self.call(arguments);
        assert!(!done.status.success(), "{arguments:?} should fail");
        String::from_utf8_lossy(&done.stderr).into_owned()
    }

    fn text(&self, value: &Value) -> String {
        value.as_str().unwrap_or_else(|| panic!("{value} in {:?}", self.root)).to_owned()
    }

    fn propose(&self, id: &str) -> String {
        self.text(&self.json(&["quick", "launch", id])["id"])
    }

    fn files(&self) -> Vec<PathBuf> {
        let folder = fs::read_dir(self.root.path().join("home/Library/LaunchAgents"));
        folder.into_iter().flatten().map(|one| one.unwrap().path()).collect()
    }

    /// 記下叫了 `launchctl` 做哪些事，然後清空
    fn asked(&self) -> Vec<String> {
        let file = self.root.path().join("bin/asked");
        let found = fs::read_to_string(&file).unwrap_or_default().lines().map(str::to_owned).collect();
        drop(fs::remove_file(file));
        found
    }

    fn standing(&self) -> String {
        self.text(&self.json(&["quick", "list"])[0]["launch"])
    }

    /// 當作一分鐘過去了；回傳改過的時間
    fn wait(&self) -> i64 {
        let file = self.root.path().join("data/agent-management/quick.json");
        let mut saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let earlier = saved["commands"][0]["anchor"].as_i64().unwrap() - 61;
        saved["commands"][0]["anchor"] = earlier.into();
        fs::write(&file, saved.to_string()).unwrap();
        earlier
    }

    fn anchor(&self) -> i64 {
        let saved = fs::read(self.root.path().join("data/agent-management/quick.json")).unwrap();
        serde_json::from_slice::<Value>(&saved).unwrap()["commands"][0]["anchor"].as_i64().unwrap()
    }
}

#[test]
fn nothing_is_placed_until_the_card_is_approved() {
    let stage = Stage::new();
    let made = stage.json(&["quick", "add", "--background", "echo 'a & b'", "--schedule", "1m"]);
    let id = &stage.text(&made["id"]);
    assert_eq!(stage.standing(), "off");
    assert!(stage.refused(&["approval", "add", "schedule:launch", "--target", id]).contains("quick launch"));

    let card = &stage.propose(id);
    assert_eq!((stage.standing().as_str(), stage.files().len(), stage.asked().len()), ("waiting", 0, 0));
    assert!(stage.refused(&["quick", "launch", id]).contains("already waiting"));
    let shown = stage.json(&["approval", "show", card])["content"]["body"].to_string();
    for part in ["echo 'a & b'", "Every 1 min", "Library/LaunchAgents/io.github.agent-management.quick."] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    assert!(stage.refused(&["approval", "edit", card, "--body", "x"]).contains("propose it again"));

    stage.json(&["approval", "approve", card]);
    let files = stage.files();
    assert_eq!((files.len(), stage.standing().as_str()), (1, "on"));
    assert_eq!(stage.asked(), ["bootout", "bootstrap"]);
    // macOS 讀得懂，而且叫的是這一個
    let read = Command::new("/usr/bin/plutil").args(["-convert", "json", "-o", "-"]).arg(&files[0]).output().unwrap();
    let agent: Value = serde_json::from_slice(&read.stdout).unwrap();
    assert_eq!(agent["ProgramArguments"].as_array().unwrap()[1..], ["quick", "due", "--only", id.as_str()]);
    assert_eq!(agent["EnvironmentVariables"]["XDG_DATA_HOME"], stage.root.path().join("data").to_str().unwrap());

    // 時間沒到不跑；到了跑一次，開著的視窗就不會再跑
    assert_eq!(stage.json(&["quick", "due", "--only", id]), serde_json::json!([]));
    stage.wait();
    assert_eq!(stage.json(&["quick", "due", "--only", id])[0]["ok"], true);
    assert_eq!(stage.json(&["quick", "due"]), serde_json::json!([]));

    // 拿掉不必核可
    stage.json(&["quick", "launch", id, "--off"]);
    assert_eq!((stage.files().len(), stage.standing().as_str(), stage.asked()), (0, "off", vec!["bootout".to_owned()]));
}

#[test]
fn a_changed_command_has_to_be_approved_again() {
    let stage = Stage::new();
    let made = stage.json(&["quick", "add", "--background", "echo one", "--schedule", "1m"]);
    let id = &stage.text(&made["id"]);
    stage.json(&["approval", "approve", &stage.propose(id)]);
    let change = |text: &str| stage.json(&["quick", "set", id, "--background", text, "--schedule", "1m"]);
    // 只換名稱不影響
    stage.json(&["quick", "set", id, "--background", "echo one", "--schedule", "1m", "--name", "One"]);
    assert_eq!(stage.standing(), "on");

    // 自己把檔案刪了：macOS 還記得它，再核可一次照樣放得回去
    fs::remove_file(&stage.files()[0]).unwrap();
    assert_eq!(stage.standing(), "stale");
    stage.json(&["approval", "approve", &stage.propose(id)]);
    assert_eq!((stage.standing().as_str(), stage.files().len()), ("on", 1));

    change("echo two");
    assert_eq!((stage.standing().as_str(), stage.files().len()), ("stale", 0));
    // 還是被叫起來了：不跑，也不算跑過
    let before = stage.wait();
    assert!(stage.refused(&["quick", "due", "--only", id]).contains("not what you approved"));
    assert_eq!(stage.anchor(), before);

    // 卡片開出來之後又改：核可也不放
    let card = &stage.propose(id);
    change("echo three");
    assert!(stage.refused(&["approval", "approve", card]).contains("changed after the card"));
    assert_eq!((stage.standing().as_str(), stage.files().len()), ("stale", 0));
    // 再提一次會換掉舊的卡片；macOS 沒收下就不留一半
    fs::write(stage.root.path().join("bin/broken"), "").unwrap();
    let again = &stage.propose(id);
    assert_eq!(stage.json(&["approval", "list"]).as_array().unwrap().len(), 1);
    assert!(stage.refused(&["approval", "approve", again]).contains("Bootstrap failed"));
    assert_eq!(stage.files().len(), 0);
    fs::remove_file(stage.root.path().join("bin/broken")).unwrap();
    stage.json(&["approval", "approve", again]);
    assert_eq!(stage.standing(), "on");

    // 刪掉一起拿掉，放回來也不會自己回去
    stage.json(&["quick", "rm", id]);
    assert_eq!(stage.files().len(), 0);
    stage.json(&["quick", "restore", id]);
    assert_eq!((stage.standing().as_str(), stage.files().len()), ("off", 0));
}
