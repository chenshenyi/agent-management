//! 逐行意見的端到端測試：寫下、跟著程式碼移動、一次送給 session、放進核可。

use std::env;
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

/// 假的 `gh`：目前分支有一個開著的 PR
const GH: &str = r#"#!/bin/sh
case "$1 $2" in
"pr list") echo '[{"number":7,"state":"OPEN","isDraft":false,"url":"https://github.com/o/r/pull/7"}]';;
*) echo '[]';;
esac"#;

#[test]
fn a_review_goes_to_approvals_on_the_line_of_the_pushed_version() {
    let root = TempDir::new().unwrap();
    let work = root.path().join("shop");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("a.rs"), "one\ntwo\n").unwrap();
    git(&work, &["init", "-q", "-b", "feat"]);
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "first"]);
    git(&work, &["remote", "add", "origin", "https://github.com/o/r.git"]);
    // 推上去過，但上游是 main：不能拿 main 的 commit 去留言
    git(&work, &["update-ref", "refs/remotes/origin/feat", "HEAD"]);
    git(&work, &["commit", "-q", "--allow-empty", "-m", "elsewhere"]);
    git(&work, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&work, &["branch", "-q", "--set-upstream-to=origin/main"]);
    let pushed = Command::new("git").arg("-C").arg(&work).args(["rev-parse", "HEAD~1"]).output().unwrap();
    let pushed = String::from_utf8(pushed.stdout).unwrap();
    // 本機又多了一行，還沒推
    fs::write(work.join("a.rs"), "local\none\ntwo\n").unwrap();
    let bin = root.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    script(&bin.join("gh"), GH);
    let path = format!("{}:{}", bin.display(), env::var("PATH").unwrap());
    let dir = work.to_str().unwrap();
    for (line, text) in [("3", "why two"), ("1", "not pushed")] {
        assert!(run(root.path(), &["comment", "add", "a.rs", line, text, "--dir", dir]).status.success());
    }
    let output = command(root.path()).args(["comment", "review", "--dir", dir]).env("PATH", &path).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));

    let waiting = json(root.path(), &["approval", "list", "--dir", dir, "--json"]);
    let found = |text: &str| {
        let all = waiting.as_array().unwrap();
        all.iter().find(|one| one["content"]["body"].as_str().unwrap().ends_with(text)).unwrap().clone()
    };
    let inline = found("why two");
    assert_eq!((&inline["kind"], &inline["state"]), (&"github:review".into(), &"pending".into()));
    let content = &inline["content"];
    assert_eq!((&content["target"], &content["file"], &content["line"]), (&"7".into(), &"a.rs".into(), &2.into()));
    assert_eq!(content["commit"], pushed.trim());
    // 還沒推的那一行沒有地方可放：引用程式碼
    let quoted = &found("not pushed")["content"];
    assert!(quoted["line"].is_null() && quoted["body"].as_str().unwrap().contains("```\nlocal\n```"), "{quoted}");
    let all = json(root.path(), &["comment", "list", "--dir", dir, "--json"]);
    assert!(all.as_array().unwrap().iter().all(|one| one["state"] == "sent"), "{all}");
}
