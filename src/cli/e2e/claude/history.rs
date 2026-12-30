use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;

use super::super::end_to_end::{command, json, run};
use am_chat::transcripts;

const FIRST: &str = "11111111-1111-4111-8111-111111111111";

/// 別處開著的（假 claude 不給 pid，也就停不了、刪不掉），所以走不到真的垃圾桶
#[test]
fn a_conversation_open_elsewhere_is_not_deleted_and_only_the_user_may_ask_to_stop() {
    let root = tempfile::tempdir().unwrap();
    let work = fs::canonicalize(root.path()).unwrap().join("work");
    let folder = root.path().join("claude/projects").join(transcripts::folder_name(&work));
    for one in [&work, &folder] {
        fs::create_dir_all(one).unwrap();
    }
    let line = serde_json::json!({ "type": "user", "cwd": work, "message": { "content": "talk" } });
    let record = folder.join(format!("{FIRST}.jsonl"));
    fs::write(&record, format!("{line}\n")).unwrap();
    let fake = root.path().join("claude-fake");
    fs::write(&fake, format!("#!/bin/sh\necho '[{{\"sessionId\":\"{FIRST}\"}}]'\n")).unwrap();
    fs::set_permissions(&fake, Permissions::from_mode(0o755)).unwrap();
    assert!(run(root.path(), &["config", "set", "claude.program", fake.to_str().unwrap()]).status.success());
    let dir = work.to_str().unwrap();

    let refused = |arguments: &[&str], agent: bool, reason: &str| {
        let mut asked = command(root.path());
        if agent {
            asked.env("CLAUDECODE", "1");
        }
        let output = asked.args(arguments).output().unwrap();
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(3), "{arguments:?}: {said}");
        assert!(said.contains(reason), "{arguments:?}: {said}");
    };
    refused(&["forget", FIRST, "--dir", dir], false, "It is running");
    refused(&["forget", FIRST, "--dir", dir, "--stop"], false, "cannot be identified");
    refused(&["forget", FIRST, "--dir", dir, "--stop"], true, "Only you");
    refused(&["rm", "nothing", "--stop"], true, "Only you");
    refused(&["rm", "nothing", "other"], false, "Deleted 0");
    assert!(record.is_file());
    assert_eq!(json(root.path(), &["history", "--dir", dir, "--json"])[0]["id"], FIRST);
}
