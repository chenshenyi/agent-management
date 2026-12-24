//! 模擬器與驗收截圖的端到端測試，用假的工具（`tools`）。

mod cards;
mod tools;

use std::fs;
use std::process::Command;
use std::thread;
use std::time::Duration;

use tools::{Installed, Stage};

#[test]
fn without_tools_it_says_what_is_missing_and_with_one_only_that_one_is_listed() {
    let none = Stage::new(Installed::Nothing);
    let nothing = none.json(&["device", "list"]);
    assert_eq!(nothing["devices"].as_array().unwrap().len(), 0, "{nothing}");
    assert_eq!(nothing["problems"].as_array().unwrap().len(), 2, "{nothing}");
    for (platform, missing) in [("ios", "Xcode"), ("android", "Android SDK")] {
        none.refuses(&["device", "boot", "--platform", platform], 3, missing);
    }

    let android = Stage::new(Installed::AndroidOnly);
    let found = android.json(&["device", "list"]);
    let ids: Vec<_> = found["devices"].as_array().unwrap().iter().map(|one| one["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["Pixel_7", "Pixel_8"]);
    assert!(found["problems"][0].as_str().unwrap().contains("Xcode"), "{found}");
}

#[test]
fn each_worktree_has_its_own_device_and_only_what_was_started_here_is_shut_down() {
    let stage = Stage::new(Installed::Both);
    let other = stage.root.path().join("other");
    let added = Command::new("git")
        .arg("-C")
        .arg(&stage.repository)
        .args(["worktree", "add", "--quiet"])
        .arg(&other)
        .output()
        .unwrap();
    assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stderr));
    for (platform, first, second) in [("ios", "U-1", "U-2"), ("android", "Pixel_7", "Pixel_8")] {
        let boot = ["device", "boot", "--platform", platform];
        assert_eq!(stage.json(&boot)["id"], first);
        assert_eq!(stage.json_in(&other, &boot)["id"], second);
        // 再要一次還是同一台
        assert_eq!(stage.json(&boot)["id"], first);
        let listed = stage.device(second);
        assert_eq!((&listed["mine"], &listed["started"]), (&false.into(), &true.into()), "{listed}");
        assert!(listed["worktree"].as_str().unwrap().ends_with("other"), "{listed}");
        stage.refuses(&["device", "boot", second], 3, "used by");

        stage.json(&["device", "shutdown", "--platform", platform]);
        assert_eq!(stage.device(first)["booted"], false);
        assert_eq!(stage.device(second)["booted"], true, "別的 worktree 的不動");
    }
}

#[test]
fn a_device_the_user_opened_is_used_but_never_shut_down() {
    let stage = Stage::new(Installed::Both);
    stage.mark("booted-U-1");
    fs::write(stage.fake("running-5554"), "Pixel_7\n").unwrap();
    for (platform, id) in [("ios", "U-1"), ("android", "Pixel_7")] {
        // 沒指定時挑關著的，不動使用者開著的
        assert_ne!(stage.json(&["device", "boot", "--platform", platform])["id"], id);
        stage.json(&["device", "shutdown", "--platform", platform]);
        // 只是看一下視窗：不會變成這個 worktree 的
        assert_eq!(stage.json(&["device", "open", "--only", id])["id"], id);
        assert_eq!(stage.device(id)["mine"], false);
        stage.json(&["device", "boot", id]);
        assert_eq!(stage.device(id)["started"], false);
        stage.refuses(&["device", "shutdown", "--platform", platform], 3, "left running");
        assert_eq!(stage.device(id)["booted"], true);
    }
    assert!(!stage.log().contains("shutdown U-1") && !stage.log().contains("emulator-5554 emu kill"));
}

#[test]
fn what_was_started_here_and_reopened_by_the_user_is_theirs() {
    let stage = Stage::new(Installed::Both);
    stage.json(&["device", "boot", "--platform", "ios"]);
    fs::remove_file(stage.fake("booted-U-1")).unwrap();
    assert_eq!(stage.device("U-1")["started"], false);
    stage.mark("booted-U-1");
    stage.refuses(&["device", "shutdown", "--platform", "ios"], 3, "");
}

/// 查完清單到開機之間，使用者自己把那台開起來了：`simctl boot` 失敗，但那台不是我們的
#[test]
fn a_device_the_user_started_meanwhile_is_left_running() {
    let stage = Stage::new(Installed::Both);
    stage.mark("boot-races");
    stage.refuses(&["device", "boot", "--platform", "ios"], 1, "current state: Booted");
    let found = stage.device("U-1");
    assert_eq!((&found["booted"], &found["started"]), (&true.into(), &false.into()), "{found}");
    assert!(!stage.log().contains("simctl shutdown"), "{}", stage.log());
}

#[test]
fn a_boot_that_fails_or_takes_too_long_leaves_nothing_behind() {
    let stage = Stage::new(Installed::Both);
    let off = |id: &str| {
        let found = stage.device(id);
        assert_eq!((&found["booted"], &found["started"]), (&false.into(), &false.into()), "{found}");
    };
    stage.mark("boot-fails");
    stage.refuses(&["device", "boot", "--platform", "ios"], 1, "Unable to boot");
    off("U-1");

    fs::remove_file(stage.fake("boot-fails")).unwrap();
    assert!(!stage.log().contains("simctl shutdown"), "boot 失敗時沒有東西要關：{}", stage.log());
    stage.mark("boot-hangs");
    stage.refuses(&["device", "boot", "--platform", "ios", "--timeout", "1"], 1, "did not answer");
    off("U-1");
    assert!(stage.log().contains("simctl shutdown U-1"), "開到一半的要關掉：{}", stage.log());

    stage.mark("emulator-dies");
    stage.refuses(&["device", "boot", "--platform", "android"], 1, "Missing system image");
    off("Pixel_7");

    fs::remove_file(stage.fake("emulator-dies")).unwrap();
    stage.mark("never-ready");
    stage.refuses(&["device", "boot", "--platform", "android", "--timeout", "1"], 1, "not ready");
    let pid = fs::read_to_string(stage.fake("pid")).unwrap();
    thread::sleep(Duration::from_millis(200));
    let alive = Command::new("/bin/kill").args(["-0", pid.trim()]).output().unwrap().status.success();
    assert!(!alive, "開太久的模擬器要關掉");
}

#[test]
fn apps_links_and_screenshots_go_to_the_device_of_the_worktree() {
    let stage = Stage::new(Installed::Both);
    let app = stage.repository.join("Built.app");
    let apk = stage.repository.join("built.apk");
    fs::create_dir_all(&app).unwrap();
    fs::write(&apk, "x").unwrap();
    for platform in ["ios", "android"] {
        stage.refuses(&["device", "screenshot", "--platform", platform], 3, "device boot");
    }
    assert!(!stage.log().contains("simctl boot") && !stage.log().contains("emulator -avd"));
    stage.json(&["device", "boot", "--platform", "ios"]);
    stage.json(&["device", "boot", "--platform", "android"]);

    stage.json(&["device", "install", "Built.app"]);
    stage.json(&["device", "install", "built.apk"]);
    stage.json(&["device", "launch", "com.example.app", "--platform", "ios"]);
    stage.json(&["device", "launch", "com.example.app", "--platform", "android"]);
    let link = "https://a.example/?a=1&b=$(id)";
    stage.json(&["device", "open", link, "--platform", "ios"]);
    stage.json(&["device", "open", link, "--platform", "android"]);
    let log = stage.log();
    for expected in [
        "simctl install U-1",
        "install -r",
        "simctl launch U-1 com.example.app",
        "monkey -p 'com.example.app'",
        "simctl openurl U-1 https://a.example/?a=1&b=$(id)",
        "-d 'https://a.example/?a=1&b=$(id)'",
        "open -a Simulator --args -CurrentDeviceUDID U-1",
        "osascript",
    ] {
        assert!(log.contains(expected), "{expected}\n{log}");
    }

    for platform in ["ios", "android"] {
        let path = stage.json(&["device", "screenshot", "--platform", platform])["path"].clone();
        let path = path.as_str().unwrap();
        assert!(path.starts_with(stage.root.path().join("cache").to_str().unwrap()), "{path}");
        assert!(fs::read(path).unwrap().ends_with(platform.as_bytes()));
    }

    stage.refuses(&["device", "launch", "--platform", "ios", "--", "-x"], 3, "bundle id");
    stage.refuses(&["device", "open", "not a link", "--platform", "ios"], 3, "");
    // 結束碼 0 的失敗也認得出來
    stage.mark("action-fails");
    for arguments in [&["device", "install", "built.apk"][..], &["device", "open", link, "--platform", "android"]] {
        stage.refuses(arguments, 1, "adb");
    }
}
