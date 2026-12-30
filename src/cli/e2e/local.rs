//! 分支、收起來的改動、改寫與捨棄的端到端測試。真的捨棄會動到使用者的垃圾桶，只測到列出來為止。

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

use super::end_to_end::{json, run};

fn git(directory: &Path, arguments: &[&str]) -> String {
    let done = Command::new("git").arg("-C").arg(directory).args(arguments).output().unwrap();
    assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8_lossy(&done.stdout).trim().to_owned()
}

#[test]
fn branches_stashes_and_commits_are_managed_from_the_command_line() {
    let temporary = TempDir::new().unwrap();
    let root = temporary.path();
    let repository = root.join("repo");
    fs::create_dir_all(&repository).unwrap();
    git(&repository, &["init", "-q", "-b", "main"]);
    for (key, value) in [("user.name", "t"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
        git(&repository, &["config", key, value]);
    }
    let here = repository.to_str().unwrap();
    let write = |text: &str| fs::write(repository.join("a.txt"), text).unwrap();
    let ask = |arguments: &[&str]| json(root, &[&["git"], arguments, &["--dir", here, "--json"]].concat());
    let fail = |arguments: &[&str]| {
        let done = run(root, &[&["git"], arguments, &["--dir", here]].concat());
        assert_eq!(done.status.code(), Some(3), "{arguments:?}");
        String::from_utf8_lossy(&done.stderr).into_owned()
    };
    write("one");
    git(&repository, &["add", "."]);
    ask(&["commit", "-m", "one"]);

    ask(&["branch", "create", "work"]);
    ask(&["branch", "create", "spare", "--from", "main", "--stay"]);
    write("two");
    ask(&["stash", "save", "-m", "later"]);
    let stashes = ask(&["stash", "list"]);
    let hash = stashes[0]["hash"].as_str().unwrap();
    ask(&["stash", "pop", hash.get(..10).unwrap()]);
    assert!(fail(&["stash", "drop", hash]).contains("not there any more"));
    git(&repository, &["add", "."]);
    ask(&["commit", "-m", "two"]);
    ask(&["commit", "--amend", "-m", "second"]);
    assert_eq!(ask(&["log"])[0]["subject"], "second");
    ask(&["branch", "switch", "main"]);
    assert!(fail(&["branch", "delete", "work"]).contains("not been merged"));
    ask(&["branch", "merge", "work"]);
    ask(&["branch", "delete", "work"]);
    let left = ask(&["branch", "list"]);
    let names: Vec<_> = left["local"].as_array().unwrap().iter().map(|one| one["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 2, "{names:?}");

    assert_eq!(ask(&["undo"])["message"], "second");
    ask(&["commit", "-m", "again"]);
    ask(&["revert", "HEAD"]);
    assert_eq!(fs::read_to_string(repository.join("a.txt")).unwrap(), "one");

    write("later");
    assert!(fail(&["discard", "a.txt"]).contains("--yes"));
    assert!(!run(root, &["git", "discard", "--dir", here]).status.success(), "it has to say what to discard");
    assert_eq!(fs::read_to_string(repository.join("a.txt")).unwrap(), "later");
}

#[test]
fn a_branch_is_compared_with_its_parent_from_the_command_line() {
    let temporary = TempDir::new().unwrap();
    let root = temporary.path();
    let repository = root.join("repo");
    fs::create_dir_all(&repository).unwrap();
    git(&repository, &["init", "-q", "-b", "main"]);
    for (key, value) in [("user.name", "t"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
        git(&repository, &["config", key, value]);
    }
    let here = repository.to_str().unwrap();
    let ask = |arguments: &[&str]| json(root, &[&["git"], arguments, &["--dir", here, "--json"]].concat());
    let save = |file: &str| {
        fs::write(repository.join(file), format!("{file}\n")).unwrap();
        git(&repository, &["add", "."]);
        git(&repository, &["commit", "-qm", file]);
    };
    save("a.txt");
    ask(&["branch", "create", "side"]);
    save("side.txt");
    let compared = ask(&["compare"]);
    assert_eq!((compared["base"].as_str(), compared["added"].as_u64()), (Some("main"), Some(1)));
    assert_eq!(compared["files"][0]["path"], "side.txt");
    assert_eq!((&compared["uncommitted"], &compared["conflicts"]), (&false.into(), &serde_json::json!([])));
    assert_eq!(ask(&["compare", "--with", "side"])["files"].as_array().map(Vec::len), Some(0));
    assert_eq!(ask(&["compare", "--file", "side.txt"]).as_array().unwrap().last().unwrap()["text"], "side.txt");
    let unknown = run(root, &["git", "compare", "--with", "nope", "--dir", here]);
    assert_eq!(unknown.status.code(), Some(3));

    let renamed = ask(&["branch", "rename", "side", "kept"]);
    assert_eq!(renamed["message"], "Renamed side to kept");
    ask(&["branch", "rename", "kept", "side"]);
    // 只檢查不合併
    ask(&["branch", "switch", "main"]);
    assert_eq!(ask(&["branch", "merge", "side", "--check"])["conflicts"], serde_json::json!([]));
    assert!(!repository.join("side.txt").exists());
}
