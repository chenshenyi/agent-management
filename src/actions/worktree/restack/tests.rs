use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{preview, run};
use crate::actions::Context;
use crate::actions::session::create;
use crate::model::session::Mode;
use am_git::branches::restack::{Forecast, rebase};

fn git(place: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git").args(arguments).current_dir(place).output().unwrap();
    assert!(output.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).trim_end().to_owned()
}

fn save(place: &Path, file: &str, text: &str) {
    fs::write(place.join(file), text).unwrap();
    git(place, &["add", file]);
    git(place, &["commit", "-qm", text.trim()]);
}

struct Stage {
    root: tempfile::TempDir,
    context: Context,
}

impl Stage {
    /// `main`（`a.txt`）的 repo，claude 換成什麼對話都沒開著的腳本
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let program = root.path().join("claude-fake");
        fs::write(&program, "#!/bin/sh\necho '[]'\n").unwrap();
        fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
        let file = context.local.config_file();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, format!("[claude]\nprogram = \"{}\"\n", program.display())).unwrap();
        let stage = Self { root, context };
        let repo = stage.place("repo");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        for (key, value) in [("user.name", "t"), ("user.email", "t@t"), ("commit.gpgsign", "false")] {
            git(&repo, &["config", key, value]);
        }
        save(&repo, "a.txt", "one\n");
        stage
    }

    fn place(&self, name: &str) -> PathBuf {
        fs::canonicalize(self.root.path()).unwrap().join(name)
    }

    /// 從 `parent` 開一個掛在它底下的 worktree
    fn worktree(&self, name: &str, parent: &Path) -> PathBuf {
        let path = self.place(name);
        git(parent, &["worktree", "add", "-q", "-b", name, path.to_str().unwrap()]);
        if parent != self.place("repo") {
            let placed = self.context.workspace.update(|workspace| {
                workspace.parents.insert(path.clone(), parent.to_path_buf());
                Ok(())
            });
            placed.unwrap();
        }
        path
    }

    fn blocked(&self, top: &Path) -> String {
        preview(&self.context, top)
            .map_or_else(|problem| problem.to_string(), |found| found.blocked.unwrap_or_default())
    }
}

fn subjects(place: &Path) -> String {
    git(place, &["log", "--format=%s", "--reverse"]).replace('\n', ",")
}

/// HEAD、分支、工作目錄與 index
fn everything(place: &Path) -> [String; 5] {
    [
        git(place, &["rev-parse", "HEAD"]),
        git(place, &["symbolic-ref", "HEAD"]),
        git(place, &["status", "--porcelain", "--untracked-files=all"]),
        git(place, &["ls-files", "-s"]),
        fs::read_to_string(place.join("a.txt")).unwrap(),
    ]
}

#[test]
fn one_level_at_a_time_and_old_parent_commits_are_not_replayed() {
    let stage = Stage::new();
    let parent = stage.worktree("parent", &stage.place("repo"));
    save(&parent, "p.txt", "p1\n");
    let child = stage.worktree("child", &parent);
    save(&child, "c.txt", "c1\n");
    let grandchild = stage.worktree("grandchild", &child);
    save(&grandchild, "g.txt", "g1\n");
    assert!(stage.blocked(&child).contains("Already up to date"));

    save(&stage.place("repo"), "m.txt", "m1\n");
    let found = preview(&stage.context, &parent).unwrap();
    assert_eq!((found.plan.behind, found.plan.replay.len(), found.blocked), (1, 1, None));
    let said = run(&stage.context, &parent).unwrap();
    assert!(said.contains("Restacked parent onto main") && said.contains("child below it"), "{said}");
    assert!(!said.contains("grandchild"), "只說直接掛在底下的：{said}");
    assert_eq!(subjects(&parent), "one,m1,p1");

    // 父分支被改寫過：舊的 p1 不再播一次
    let rewritten = preview(&stage.context, &child).unwrap();
    assert_eq!(rewritten.plan.replay.iter().map(|one| one.subject.as_str()).collect::<Vec<_>>(), ["c1"]);
    assert!(run(&stage.context, &child).unwrap().contains("grandchild below it"));
    assert_eq!(subjects(&child), "one,m1,p1,c1");
    run(&stage.context, &grandchild).unwrap();
    assert_eq!(subjects(&grandchild), "one,m1,p1,c1,g1");
}

#[test]
fn an_amended_parent_commit_is_left_behind() {
    let stage = Stage::new();
    let parent = stage.worktree("parent", &stage.place("repo"));
    save(&parent, "a.txt", "old\n");
    let child = stage.worktree("child", &parent);
    save(&child, "c.txt", "c1\n");
    fs::write(parent.join("a.txt"), "new\n").unwrap();
    git(&parent, &["commit", "-qam", "new", "--amend"]);
    // 一般的合併會衝突（兩邊都改了 a.txt），只接自己的不會
    let found = preview(&stage.context, &child).unwrap();
    let left: Vec<_> = found.plan.left_out.iter().map(|one| one.subject.as_str()).collect();
    assert_eq!((left, &found.forecast, &found.blocked), (vec!["old"], &Forecast::Clean, &None));
    run(&stage.context, &child).unwrap();
    assert_eq!(subjects(&child), "one,new,c1");
}

#[test]
fn a_commit_made_here_is_kept_even_if_the_parent_once_had_it() {
    let stage = Stage::new();
    let parent = stage.worktree("parent", &stage.place("repo"));
    let child = stage.worktree("child", &parent);
    save(&child, "c.txt", "c1\n");
    // 併進父分支又拿掉：父分支的 reflog 記得 c1，但它是在這裡做的
    git(&parent, &["merge", "-q", "--ff-only", "child"]);
    git(&parent, &["reset", "-q", "--hard", "HEAD~1"]);
    save(&parent, "p.txt", "p1\n");
    run(&stage.context, &child).unwrap();
    assert_eq!(subjects(&child), "one,p1,c1");
}

#[test]
fn what_stops_it_is_said_and_nothing_changes() {
    let stage = Stage::new();
    let repo = stage.place("repo");
    assert!(stage.blocked(&repo).contains("parent branch itself"));
    let child = stage.worktree("child", &repo);
    save(&child, "a.txt", "child\n");
    save(&repo, "a.txt", "main\n");
    let before = everything(&child);
    let found = preview(&stage.context, &child).unwrap();
    assert!(matches!(&found.forecast, Forecast::Conflicts(clash) if clash.files == ["a.txt"]));
    assert!(run(&stage.context, &child).unwrap_err().to_string().contains("would conflict"));

    fs::write(child.join("new.txt"), "untracked").unwrap();
    assert!(stage.blocked(&child).contains("uncommitted changes"));
    fs::remove_file(child.join("new.txt")).unwrap();

    let session = create(&stage.context, &child, "talk", "").unwrap();
    let lease = stage.context.store.acquire(&session.id, Mode::Terminal).unwrap();
    assert!(stage.blocked(&child).contains("“talk” is still using"));
    drop(lease);
    assert_eq!(everything(&child), before);

    git(&child, &["merge", "-q", "-X", "ours", "-m", "merged", "main"]);
    save(&repo, "m.txt", "m1\n");
    assert!(stage.blocked(&child).contains("merge commits"));

    let rebasing = stage.worktree("rebasing", &repo);
    save(&rebasing, "a.txt", "mine\n");
    save(&repo, "a.txt", "theirs\n");
    assert!(
        !Command::new("git").args(["rebase", "-q", "main"]).current_dir(&rebasing).output().unwrap().status.success()
    );
    assert!(stage.blocked(&rebasing).contains("still unfinished"));
}

#[test]
fn an_ignored_file_is_never_overwritten() {
    let stage = Stage::new();
    let repo = stage.place("repo");
    let child = stage.worktree("child", &repo);
    save(&repo, "env", "tracked\n");
    fs::write(repo.join(".git/info/exclude"), "env\n").unwrap();
    fs::write(child.join("env"), "secret").unwrap();
    assert!(stage.blocked(&child).contains("env is in the way"));
    assert_eq!(fs::read_to_string(child.join("env")).unwrap(), "secret");
}

#[test]
fn pushed_commits_get_a_warning_about_force_pushing() {
    let stage = Stage::new();
    let repo = stage.place("repo");
    let child = stage.worktree("child", &repo);
    save(&child, "c.txt", "c1\n");
    save(&repo, "m.txt", "m1\n");
    assert_eq!(preview(&stage.context, &child).unwrap().warning(), None);
    git(&repo, &["init", "-q", "--bare", "../origin.git"]);
    git(&repo, &["remote", "add", "origin", "../origin.git"]);
    git(&child, &["push", "-q", "origin", "child"]);
    assert!(preview(&stage.context, &child).unwrap().warning().unwrap().contains("force push"));
    assert!(run(&stage.context, &child).unwrap().contains("force push"));
}

/// 預覽沒看出來、真的做的時候才衝突（或 hook 之類讓它停下來）：跟動手前一模一樣
#[test]
fn a_conflict_during_the_rebase_puts_everything_back() {
    let stage = Stage::new();
    let repo = stage.place("repo");
    let child = stage.worktree("child", &repo);
    save(&child, "c.txt", "c1\n");
    save(&child, "a.txt", "child\n");
    save(&repo, "a.txt", "main\n");
    fs::write(child.join("ignored.log"), "keep").unwrap();
    fs::write(repo.join(".git/info/exclude"), "*.log\n").unwrap();
    let before = everything(&child);
    let onto = git(&repo, &["rev-parse", "main"]);
    let fork = git(&child, &["merge-base", "main", "HEAD"]);
    let said = rebase(&child, &onto, &fork).unwrap_err().to_string();
    assert!(said.contains("as it was before"), "{said}");
    assert_eq!(everything(&child), before);
    assert_eq!(fs::read_to_string(child.join("ignored.log")).unwrap(), "keep");
    assert!(!child.join(git(&child, &["rev-parse", "--git-path", "rebase-merge"])).exists());
}
