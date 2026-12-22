//! 逐行意見的端到端測試：寫下、跟著程式碼移動、一次送給 session、放進核可。

use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use serde_json::json as value;
use tempfile::TempDir;

use super::end_to_end::{command, json, run};

fn script(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    assert!(Command::new("chmod").arg("+x").arg(path).status().unwrap().success());
}

fn git(directory: &Path, arguments: &[&str]) {
    let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
    assert!(Command::new("git").arg("-C").arg(directory).args(who).args(arguments).status().unwrap().success());
}

#[test]
fn comments_are_written_sent_together_and_resolved() {
    let root = TempDir::new().unwrap();
    let work = root.path().join("shop");
    fs::create_dir_all(work.join("src")).unwrap();
    fs::write(work.join("src/a.rs"), "one\ntwo\nthree\n").unwrap();
    git(&work, &["init", "-q", "-b", "feat"]);
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "first"]);
    let dir = work.to_str().unwrap();
    let ok = |arguments: &[&str]| {
        let output = run(root.path(), &[&["comment"], arguments, &["--dir", dir]].concat());
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
    };
    ok(&["add", "src/a.rs", "2-3", "Join these"]);
    ok(&["add", "src/a.rs", "1", "Why was this here?", "--removed"]);
    for wrong in [["add", "src/a.rs", "9", "x"], ["add", "src/a.rs", "x", "x"], ["add", "../b", "1", "x"]] {
        assert!(!run(root.path(), &[&["comment"], &wrong[..], &["--dir", dir]].concat()).status.success(), "{wrong:?}");
    }
    let list = || json(root.path(), &["comment", "list", "--dir", dir, "--json"]);
    let all = list();
    assert_eq!((&all[0]["line"], &all[0]["last"], &all[0]["code"]), (&2.into(), &3.into(), &value!(["two", "three"])));
    assert_eq!((&all[1]["removed"], &all[1]["state"]), (&true.into(), &"open".into()));

    // 還沒有 session：新開一個，只送一則訊息；行號是送出當時的
    fs::write(work.join("src/a.rs"), "zero\none\ntwo\nthree\n").unwrap();
    let (claude, told) = (root.path().join("claude-fake"), root.path().join("told"));
    let answer = r#"{"type":"result","is_error":false,"result":"ok"}"#;
    let asked = "case \"$1\" in agents) echo '[]'; exit 0;; --help|--version) exit 0;; esac";
    script(&claude, &format!("#!/bin/sh\n{asked}\ncat >> '{}'\necho '{answer}'\n", told.display()));
    assert!(run(root.path(), &["config", "set", "claude.program", claude.to_str().unwrap()]).status.success());
    let output = command(root.path()).args(["comment", "send", "--dir", dir]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let arrived = (0..200).any(|_| {
        thread::sleep(Duration::from_millis(50));
        fs::read_to_string(&told).is_ok_and(|text| text.contains("Why was this here?"))
    });
    let text = fs::read_to_string(&told).unwrap_or_default();
    assert!(arrived && text.contains("## src/a.rs:3-4\n\n```\ntwo\nthree\n```\n\nJoin these"), "{text}");
    assert_eq!(json(root.path(), &["list", "--json"]).as_array().unwrap().len(), 1);
    assert!(list().as_array().unwrap().iter().all(|one| one["state"] == "sent"));

    // 沒有還沒送的；目前分支也沒有 MR
    assert_eq!(run(root.path(), &["comment", "send", "--dir", dir]).status.code(), Some(3));
    let id = list()[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(run(root.path(), &["comment", "review", &id, "--dir", dir]).status.code(), Some(3));
    ok(&["resolve", &id]);
    ok(&["clear"]);
    assert_eq!(list().as_array().unwrap().len(), 1);
}
