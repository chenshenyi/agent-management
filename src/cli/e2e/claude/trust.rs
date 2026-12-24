//! 在 Claude Code 裡信任一個資料夾：家目錄與 `.claude.json` 都是暫存的，claude 是假的。

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Output;

use serde_json::Value;
use tempfile::TempDir;

use super::talk::until;
use crate::end_to_end::{command, json};
use crate::plugins::scan::commit;

const STATE: &str = r#"{"userID": "someone", "big": 12345678901234567890, "projects": {"/other": {}}}"#;

fn run(root: &Path, agent: bool, arguments: &[&str]) -> Output {
    let mut command = command(root);
    command.env("HOME", root.join("home")).args(arguments);
    if agent {
        command.env("CLAUDECODE", "1");
    }
    command.output().unwrap()
}

#[test]
fn only_a_person_can_trust_a_folder_and_then_it_runs_in_the_background() {
    let root = TempDir::new().unwrap();
    let root = &fs::canonicalize(root.path()).unwrap();
    let (work, state) = (root.join("work"), root.join("claude/.claude.json"));
    for folder in [&work.join(".claude"), &root.join("claude"), &root.join("home")] {
        fs::create_dir_all(folder).unwrap();
    }
    let hook = r#"{"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "./after.sh"}]}]}}"#;
    fs::write(work.join(".claude/settings.json"), hook).unwrap();
    commit(&work);
    fs::write(&state, STATE).unwrap();
    let kept = || fs::read_to_string(&state).unwrap();
    let at = work.to_str().unwrap();
    let trust = ["claude", "trust", "--dir", at];
    let confirmed = ["claude", "trust", "--dir", at, "--yes"];

    // 讀不懂、沒有這個檔案：不當成已經信任，也不寫
    for broken in [Some("{\"key\": \"top-secret\""), Some("[\"top-secret\"]"), None] {
        match broken {
            Some(text) => fs::write(&state, text).unwrap(),
            None => fs::remove_file(&state).unwrap(),
        }
        let failed = run(root, false, &confirmed);
        let said = [failed.stdout, failed.stderr].concat();
        assert!(!failed.status.success() && !String::from_utf8_lossy(&said).contains("top-secret"), "{broken:?}");
        assert_eq!(fs::read_to_string(&state).ok().as_deref(), broken);
    }
    fs::write(&state, STATE).unwrap();

    // agent 一律拒絕，連看都不用看
    for arguments in [&trust[..], &confirmed] {
        let refused = run(root, true, arguments);
        assert_eq!((refused.status.code(), kept().as_str()), (Some(3), STATE), "{arguments:?}");
        assert!(String::from_utf8_lossy(&refused.stderr).contains("from inside Claude Code"));
    }
    // 沒帶 `--yes` 只顯示
    let shown = run(root, false, &trust);
    let said = String::from_utf8_lossy(&shown.stdout).into_owned();
    assert_eq!((shown.status.code(), kept().as_str()), (Some(3), STATE));
    assert!(said.contains(at) && said.contains(".claude/settings.json — hook Stop: ./after.sh"), "{said}");
    assert!(!said.contains("someone"), "{said}");

    let done = run(root, false, &confirmed);
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    let added = format!(r#""projects": {{"/other": {{}},"{at}": {{"hasTrustDialogAccepted": true}}}}}}"#);
    assert_eq!(kept(), STATE.replace(r#""projects": {"/other": {}}}"#, &added));
    let again: Value = serde_json::from_slice(&run(root, false, &[&trust[..], &["--json"]].concat()).stdout).unwrap();
    assert_eq!(again["trusted"], true);

    let fake = root.join("fake");
    fs::write(&fake, "#!/bin/sh\necho \"$*\" >> \"$(dirname \"$0\")/calls\"\n").unwrap();
    fs::set_permissions(&fake, Permissions::from_mode(0o755)).unwrap();
    assert!(run(root, false, &["config", "set", "claude.program", fake.to_str().unwrap()]).status.success());
    assert_eq!(json(root, &["new", "hi", "--dir", at, "--json"])["launch"], "background");
    until("claude 啟動", || fs::read_to_string(root.join("calls")).is_ok_and(|calls| calls.contains("--session-id")));
}
