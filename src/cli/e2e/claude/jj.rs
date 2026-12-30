//! 用 jj 管理的 repo：假的 `jj` 回答 bookmark 與 change id，repo 只建出 `.jj` 的樣子。
//! 有真的 jj 才跑的那一個標 `ignored`。

use std::env;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

use crate::end_to_end::command;
use crate::plugins::scan::commit;

fn git(directory: &Path, arguments: &[&str]) {
    let mut command = Command::new("git");
    command.arg("-C").arg(directory).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(arguments);
    assert!(command.status().unwrap().success(), "{arguments:?}");
}

/// `PATH` 最前面放假的 `jj`
fn run(root: &Path, arguments: &[&str]) -> Output {
    let path = format!("{}:{}", root.join("bin").display(), env::var("PATH").unwrap());
    command(root).env("PATH", path).args(arguments).output().unwrap()
}

fn json(root: &Path, arguments: &[&str]) -> Value {
    let output = run(root, arguments);
    assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

/// 停在 detached HEAD 的 jj repo
fn setup(root: &Path) -> PathBuf {
    let work = root.join("work");
    fs::create_dir_all(work.join(".jj")).unwrap();
    fs::write(work.join(".jj/.gitignore"), "/*\n").unwrap();
    fs::write(work.join("a.txt"), "a").unwrap();
    commit(&work);
    git(&work, &["branch", "topic"]);
    git(&work, &["switch", "-q", "--detach"]);
    let jj = root.join("bin/jj");
    fs::create_dir_all(root.join("bin")).unwrap();
    // 沒帶不快照的旗標就失敗
    let script = "#!/bin/sh\ncase \"$*\" in *--ignore-working-copy*) printf 'qpvuntsm\\ttrue\\t\\nrlvkpnrz\\tfalse\\tfeat\\n';; *) exit 1;; esac\n";
    fs::write(&jj, script).unwrap();
    fs::set_permissions(&jj, Permissions::from_mode(0o755)).unwrap();
    work
}

#[test]
fn a_jj_repo_shows_its_bookmark_and_refuses_what_would_tangle_it() {
    let root = TempDir::new().unwrap();
    let (root, work) = (root.path(), setup(root.path()));
    let dir = work.to_str().unwrap();
    assert!(run(root, &["root", "add", dir]).status.success());

    let status = json(root, &["git", "status", "--dir", dir, "--json"]);
    assert_eq!((&status["jj"]["change"], &status["jj"]["bookmarks"][0]), (&"qpvuntsm".into(), &"feat".into()));
    // `.jj` 跟 `.git` 一樣不能動
    let moved = run(root, &["file", "mv", ".jj", "gone", "--dir", dir]);
    assert!(String::from_utf8_lossy(&moved.stderr).contains(".jj is left alone") && work.join(".jj").is_dir());
    let tree = json(root, &["tree", "--json"]);
    let row = tree["nodes"].as_array().unwrap().iter().find(|one| one["jj"].is_string()).unwrap();
    assert_eq!((&row["branch"], &row["jj"]), (&"feat".into(), &"jj qpvuntsm".into()));

    fs::write(work.join("a.txt"), "b").unwrap();
    git(&work, &["add", "a.txt"]);
    let refusals: [(&[&str], &str); 9] = [
        (&["git", "commit", "-m", "x"], "jj commit"),
        (&["git", "commit", "-m", "x", "--amend"], "jj squash"),
        (&["git", "branch", "switch", "topic"], "jj new topic"),
        (&["git", "branch", "merge", "topic"], "jj new @- topic"),
        (&["git", "undo"], "jj squash --from @- --into @"),
        (&["git", "revert", "HEAD"], "jj revert"),
        (&["git", "push"], "jj git push"),
        (&["git", "pull"], "jj git fetch"),
        (&["git", "restack"], "jj rebase -b @"),
    ];
    let before = Command::new("git").arg("-C").arg(&work).args(["rev-parse", "HEAD"]).output().unwrap().stdout;
    for (arguments, instead) in refusals {
        let output = run(root, &[arguments, &["--dir", dir]].concat());
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(3), "{arguments:?}: {said}");
        assert!(said.contains(instead), "{arguments:?}: {said}");
    }
    let after = Command::new("git").arg("-C").arg(&work).args(["rev-parse", "HEAD"]).output().unwrap().stdout;
    assert_eq!(before, after);

    // 移除 extension：不再顯示，保護還在
    assert!(run(root, &["plugin", "disable", "jj"]).status.success());
    assert!(json(root, &["git", "status", "--dir", dir, "--json"]).get("jj").is_none());
    assert_eq!(run(root, &["git", "commit", "-m", "x", "--dir", dir]).status.code(), Some(3));

    // git 的 linked worktree 沒有 `.jj`，照一般的 git
    git(&work, &["worktree", "add", "-q", "-b", "side", "../side"]);
    let side = root.join("side");
    fs::write(side.join("c.txt"), "c").unwrap();
    git(&side, &["add", "c.txt"]);
    assert!(run(root, &["git", "commit", "-m", "c", "--dir", side.to_str().unwrap()]).status.success());
}

#[test]
#[ignore = "要 PATH 上有真的 jj"]
fn reading_a_real_jj_repo_writes_nothing() {
    let root = TempDir::new().unwrap();
    let (root, work) = (root.path(), root.path().join("work"));
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("a.txt"), "a").unwrap();
    commit(&work);
    let jj = |arguments: &[&str]| {
        let mut command = Command::new("jj");
        command.current_dir(&work).env("HOME", root).env("XDG_CONFIG_HOME", root.join("config")).args(arguments);
        let output = command.output().unwrap();
        assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    jj(&["git", "init", "--colocate"]);
    jj(&["commit", "-m", "two"]);
    jj(&["bookmark", "create", "feat", "-r", "@-"]);
    let operations = || jj(&["op", "log", "--ignore-working-copy", "--no-graph", "-T", "id.short() ++ \"\\n\""]);
    let before = operations();
    fs::write(work.join("b.txt"), "b").unwrap();
    let dir = work.to_str().unwrap();
    let status = command(root).args(["git", "status", "--dir", dir, "--json"]).output().unwrap();
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["jj"]["bookmarks"][0], "feat");
    assert!(status["jj"]["change"].as_str().is_some_and(|one| !one.is_empty()));
    assert_eq!(status["changes"].as_array().unwrap().len(), 1, ".jj 不算改動：{status}");
    assert_eq!(operations(), before);
}
