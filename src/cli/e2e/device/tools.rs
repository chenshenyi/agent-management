//! 假的 `xcrun`、`adb`、`emulator`：狀態是一個資料夾裡的記號檔，呼叫過什麼寫在 `log`。

use std::env;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::Value;
use tempfile::TempDir;

use crate::end_to_end::command;
use crate::plugins::scan::commit;

const XCRUN: &str = r#"
[ "$1" = --find ] && exit 0
shift
case "$1" in
  list)
    state() { [ -f "$FAKE/booted-$1" ] && echo Booted || echo Shutdown; }
    cat <<JSON
{"devices":{"com.apple.CoreSimulator.SimRuntime.iOS-18-2":[
  {"udid":"U-1","name":"iPhone 16","state":"$(state U-1)"},
  {"udid":"U-2","name":"iPhone 16 Pro","state":"$(state U-2)"}]}}
JSON
    ;;
  boot) [ -f "$FAKE/boot-races" ] && { : > "$FAKE/booted-$2"; echo "Unable to boot device in current state: Booted" >&2; exit 149; }
    [ -f "$FAKE/boot-fails" ] && { echo "Unable to boot the device" >&2; exit 1; }; : > "$FAKE/booted-$2" ;;
  bootstatus) [ -f "$FAKE/boot-hangs" ] && exec sleep 30 ;;
  shutdown) rm -f "$FAKE/booted-$2" ;;
  io) printf '\211PNG\r\n\032\nios' > "$4" ;;
  *) [ -f "$FAKE/action-fails" ] && { echo "No such app" >&2; exit 1; } ;;
esac
exit 0
"#;

const ADB: &str = r#"
if [ "$1" = devices ]; then
  echo "List of devices attached"
  for one in "$FAKE"/running-*; do [ -f "$one" ] && printf 'emulator-%s\tdevice\n' "${one##*running-}"; done
  exit 0
fi
port="${2#emulator-}"
shift 2
case "$*" in
  "emu avd name") cat "$FAKE/running-$port" || exit 1; echo OK ;;
  "emu kill") rm -f "$FAKE/running-$port" ;;
  "shell getprop sys.boot_completed") [ -f "$FAKE/never-ready" ] && echo 0 || echo 1 ;;
  "exec-out screencap -p") printf '\211PNG\r\n\032\nandroid' ;;
  install*) [ -f "$FAKE/action-fails" ] && echo "Failure [INSTALL_FAILED_OLDER_SDK]" ;;
  "shell am start"*) [ -f "$FAKE/action-fails" ] && echo "Error: Activity not started" ;;
esac
exit 0
"#;

const EMULATOR: &str = r#"
[ "$1" = -list-avds ] && { echo "INFO    | Storing crashdata"; echo Pixel_7; echo Pixel_8; exit 0; }
[ -f "$FAKE/emulator-dies" ] && { echo "PANIC: Missing system image" >&2; exit 1; }
name="$2"; port="$4"
echo $$ > "$FAKE/pid"
echo "$name" > "$FAKE/running-$port"
while [ -f "$FAKE/running-$port" ]; do sleep 0.1; done
"#;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Installed {
    Nothing,
    AndroidOnly,
    Both,
}

pub struct Stage {
    pub root: TempDir,
    pub repository: PathBuf,
}

impl Stage {
    pub fn new(installed: Installed) -> Self {
        let root = TempDir::new().unwrap();
        let repository = root.path().join("app");
        fs::create_dir_all(repository.join("App.xcodeproj")).unwrap();
        fs::write(repository.join("App.xcodeproj/project.pbxproj"), "x").unwrap();
        fs::write(repository.join("build.gradle"), "com.android.application").unwrap();
        commit(&repository);
        let stage = Self { root, repository };
        fs::create_dir_all(stage.fake("bin")).unwrap();
        // `xcrun` 一定要蓋掉：CI 的機器上有真的 Xcode
        stage.tool("xcrun", if installed == Installed::Both { XCRUN } else { "exit 1" });
        if installed != Installed::Nothing {
            stage.tool("adb", ADB);
            stage.tool("emulator", EMULATOR);
        }
        for name in ["open", "osascript"] {
            stage.tool(name, "exit 0");
        }
        stage
    }

    pub fn fake(&self, name: &str) -> PathBuf {
        self.root.path().join("fake").join(name)
    }

    fn tool(&self, name: &str, script: &str) {
        let file = self.fake("bin").join(name);
        let text = format!("#!/bin/sh\necho \"{name} $*\" >> \"$FAKE/log\"\n{script}\n");
        fs::write(&file, text).unwrap();
        fs::set_permissions(&file, Permissions::from_mode(0o755)).unwrap();
    }

    pub fn mark(&self, name: &str) {
        fs::write(self.fake(name), "").unwrap();
    }

    pub fn log(&self) -> String {
        fs::read_to_string(self.fake("log")).unwrap_or_default()
    }

    pub fn run_in(&self, directory: &Path, arguments: &[&str]) -> Output {
        let path = env::join_paths([self.fake("bin"), "/bin".into(), "/usr/bin".into()]).unwrap();
        command(self.root.path())
            .current_dir(directory)
            .env("PATH", path)
            .env("HOME", self.root.path().join("home"))
            .env("FAKE", self.fake(""))
            .env_remove("ANDROID_HOME")
            .env_remove("ANDROID_SDK_ROOT")
            .args(arguments)
            .output()
            .unwrap()
    }

    pub fn run(&self, arguments: &[&str]) -> Output {
        self.run_in(&self.repository, arguments)
    }

    pub fn json_in(&self, directory: &Path, arguments: &[&str]) -> Value {
        let output = self.run_in(directory, &[arguments, &["--json"]].concat());
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
        serde_json::from_slice(&output.stdout).unwrap()
    }

    pub fn json(&self, arguments: &[&str]) -> Value {
        self.json_in(&self.repository, arguments)
    }

    /// 失敗的結束碼與錯誤輸出
    pub fn fails(&self, arguments: &[&str]) -> (i32, String) {
        let output = self.run(arguments);
        assert!(!output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stdout));
        (output.status.code().unwrap(), String::from_utf8_lossy(&output.stderr).into_owned())
    }

    /// 結束碼是 `code`，錯誤輸出裡有 `reason`
    pub fn refuses(&self, arguments: &[&str], code: i32, reason: &str) {
        let (found, said) = self.fails(arguments);
        assert!(found == code && said.contains(reason), "{arguments:?}: {found} {said}");
    }

    /// `device list` 裡這一台
    pub fn device(&self, id: &str) -> Value {
        let found = self.json(&["device", "list"]);
        found["devices"].as_array().unwrap().iter().find(|one| one["id"] == id).unwrap().clone()
    }
}
