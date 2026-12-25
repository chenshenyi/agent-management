//! 收回做過的事：改最後一個 commit、收回最後一個 commit、做一個相反的 commit、把檔案還原成已暫存的內容。
//! 已經推送的 commit 不改寫，只能做相反的 commit。

use std::path::Path;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

use crate::changes::{checked, run};
use crate::sync::halted;
use crate::{commit_of, git};

fn refused<T>(message: &str) -> Outcome<T> {
    Err(Problem::Refused(message.to_owned()))
}

/// 沒有別的 git 操作停在一半
///
/// # Errors
///
/// 有合併、rebase、revert 或 cherry-pick 還沒做完。
pub fn idle(top: &Path) -> Outcome {
    let picking = ["REVERT_HEAD", "CHERRY_PICK_HEAD"].iter().any(|name| commit_of(top, name).is_some());
    if picking || halted(top).is_some() {
        return refused(tr("Another git operation is still unfinished here; finish it or abort it first"));
    }
    Ok(())
}

/// 最後一個 commit 只在本機
fn unpublished(top: &Path) -> Outcome {
    idle(top)?;
    if commit_of(top, "HEAD").is_none() {
        return refused(tr("There are no commits yet"));
    }
    let published = git(top, &["for-each-ref", "--count=1", "--contains=HEAD", "--format=%(refname)", "refs/remotes"])?;
    if !published.is_empty() {
        return refused(tr("The last commit is already on the remote; revert it instead"));
    }
    Ok(())
}

/// 把已暫存的改動併進最後一個 commit；`message` 是空的就沿用原本的訊息
///
/// # Errors
///
/// 沒有 commit、已經推送、有操作停在一半，或 git 失敗。
pub fn amend(top: &Path, message: &str) -> Outcome<String> {
    unpublished(top)?;
    let kept = message.trim().is_empty();
    let args: &[&str] = if kept { &["commit", "--amend", "--no-edit"] } else { &["commit", "--amend", "-F", "-"] };
    checked(&run(top, args, &[], (!kept).then_some(message))?, "commit ")
}

/// 收回最後一個 commit，它的改動變成已暫存；回傳它的訊息
///
/// # Errors
///
/// 沒有 commit 或是第一個、已經推送、有操作停在一半，或 git 失敗。
pub fn undo(top: &Path) -> Outcome<String> {
    unpublished(top)?;
    if commit_of(top, "HEAD^").is_none() {
        return refused(tr("This is the first commit; there is nothing to go back to"));
    }
    if commit_of(top, "HEAD^2").is_some() {
        return refused(tr("The last commit is a merge; it cannot be undone here"));
    }
    let message = git(top, &["log", "-1", "--format=%B"])?;
    git(top, &["reset", "--soft", "HEAD^"])?;
    Ok(message)
}

/// 做一個跟 `hash` 相反的 commit；merge 的跟第一個父節點比。有衝突就整個放棄，回到原本的樣子
///
/// # Errors
///
/// 沒有這個 commit、有操作停在一半、會蓋掉沒 commit 的改動，或有衝突。
pub fn revert(top: &Path, hash: &str) -> Outcome {
    idle(top)?;
    let Some(commit) = commit_of(top, hash) else {
        return Err(Problem::Refused(trf!("There is no commit {commit}", commit = hash)));
    };
    let mut args = vec!["revert", "--no-edit"];
    if commit_of(top, &format!("{commit}^2")).is_some() {
        args.extend(["-m", "1"]);
    }
    args.push(&commit);
    let output = run(top, &args, &[], None)?;
    if !output.status.success() && commit_of(top, "REVERT_HEAD").is_some() {
        git(top, &["revert", "--abort"])?;
        return refused(tr(
            "Later commits changed the same lines, so it cannot be reverted automatically; nothing was changed",
        ));
    }
    checked(&output, "git revert ").map(drop)
}

/// 工作目錄裡的 `paths` 換回已暫存（沒暫存的是最近一次 commit）的內容
///
/// # Errors
///
/// git 失敗。
pub fn restore(top: &Path, paths: &[String]) -> Outcome {
    if paths.is_empty() {
        return Ok(());
    }
    checked(&run(top, &["restore", "--worktree", "--"], paths, None)?, "git restore ").map(drop)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use super::{amend, idle, restore, revert, undo};

    fn git(top: &Path, args: &[&str]) -> String {
        let output = Command::new("git").arg("-C").arg(top).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?} {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn save(top: &Path, text: &str) -> String {
        fs::write(top.join("a.txt"), text).unwrap();
        git(top, &["add", "."]);
        git(top, &["commit", "-qm", text]);
        git(top, &["rev-parse", "HEAD"])
    }

    fn prepare(top: &Path) {
        for args in [&["init", "-q", "-b", "main"][..], &["config", "user.name", "t"], &["config", "user.email", "t@t"]]
        {
            git(top, args);
        }
    }

    #[test]
    fn only_commits_that_were_not_pushed_are_rewritten() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path();
        prepare(top);
        assert!(amend(top, "x").unwrap_err().to_string().contains("no commits"));
        save(top, "one");
        assert!(undo(top).unwrap_err().to_string().contains("first commit"));
        fs::write(top.join("b.txt"), "b").unwrap();
        git(top, &["add", "b.txt"]);
        amend(top, "").unwrap();
        assert_eq!(git(top, &["show", "--name-only", "--format=%s", "HEAD"]), "one\n\na.txt\nb.txt");
        amend(top, "新的訊息\n\n內文").unwrap();
        assert_eq!(git(top, &["log", "--format=%s"]), "新的訊息");

        save(top, "two");
        assert_eq!(undo(top).unwrap(), "two");
        assert_eq!(
            (git(top, &["log", "--format=%s"]).as_str(), git(top, &["status", "--porcelain"]).as_str()),
            ("新的訊息", "M  a.txt")
        );

        // 在 remote 的任何一個分支上都算推送過
        git(top, &["commit", "-qm", "two"]);
        git(top, &["update-ref", "refs/remotes/origin/other", "HEAD"]);
        for outcome in [amend(top, "x"), undo(top)] {
            assert!(outcome.unwrap_err().to_string().contains("already on the remote"));
        }
    }

    #[test]
    fn a_revert_that_conflicts_leaves_everything_as_it_was() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path();
        prepare(top);
        save(top, "one\n");
        let second = save(top, "two\n");
        revert(top, &second).unwrap();
        assert_eq!(fs::read_to_string(top.join("a.txt")).unwrap(), "one\n");
        save(top, "three\n");
        fs::write(top.join("mine.txt"), "mine").unwrap();
        let head = git(top, &["rev-parse", "HEAD"]);
        assert!(revert(top, &second).unwrap_err().to_string().contains("nothing was changed"));
        idle(top).unwrap();
        assert_eq!(
            (git(top, &["rev-parse", "HEAD"]), git(top, &["status", "--porcelain"])),
            (head, "?? mine.txt".to_owned())
        );
        assert!(revert(top, "nope").unwrap_err().to_string().contains("no commit"));

        // merge 的跟第一個父節點比
        git(top, &["checkout", "-q", "-b", "side", "HEAD^"]);
        git(top, &["add", "mine.txt"]);
        git(top, &["commit", "-qm", "side"]);
        git(top, &["checkout", "-q", "main"]);
        git(top, &["merge", "-q", "--no-edit", "side"]);
        revert(top, "HEAD").unwrap();
        assert!(!top.join("mine.txt").exists());
    }

    #[test]
    fn restoring_keeps_what_is_staged_and_takes_names_literally() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path();
        prepare(top);
        for name in ["*.txt", "b c.txt"] {
            fs::write(top.join(name), "one").unwrap();
        }
        save(top, "one");
        for name in ["*.txt", "b c.txt"] {
            fs::write(top.join(name), "two").unwrap();
        }
        fs::write(top.join("a.txt"), "staged").unwrap();
        git(top, &["add", "a.txt"]);
        fs::write(top.join("a.txt"), "later").unwrap();
        restore(top, &["*.txt".to_owned(), "a.txt".to_owned()]).unwrap();
        let read = |name: &str| fs::read_to_string(top.join(name)).unwrap();
        assert_eq!((read("*.txt"), read("b c.txt"), read("a.txt")), ("one".into(), "two".into(), "staged".into()));
    }
}
