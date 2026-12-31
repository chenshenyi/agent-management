//! 收回做過的事：改最後一個 commit、收回最後一個 commit、做一個相反的 commit、把檔案還原成已暫存的內容。
//! 已經推送的 commit 不改寫，只能做相反的 commit。

use std::fs;
use std::path::Path;
use std::process::Output;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

use crate::changes::{checked, run};
use crate::sync::{Operation, nothing_to_apply, unfinished};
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
    if unfinished(top).is_some() {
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

/// 把 commit 的改動怎麼套到目前分支
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Apply {
    CherryPick,
    /// 做相反的 commit
    Revert,
}

/// 有第二個父節點
#[must_use]
pub fn is_merge(top: &Path, commit: &str) -> bool {
    commit_of(top, &format!("{commit}^2")).is_some()
}

/// 認一個 commit 用的
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linear {
    pub hash: String,
    /// 作者的時間（Unix 秒）
    pub authored: i64,
    pub subject: String,
}

/// 沿第一個父節點往回、以 `tip` 結尾的最多 `count` 個，舊的在前
///
/// # Errors
///
/// git 執行不了或沒有這個 commit。
pub fn first_parents(top: &Path, tip: &str, count: usize) -> Outcome<Vec<Linear>> {
    let count = format!("--max-count={count}");
    let listed = git(top, &["log", "--first-parent", "--reverse", "--format=%H%x09%at%x09%s", &count, tip, "--"])?;
    let read = |line: &str| {
        let mut parts = line.splitn(3, '\t');
        let (hash, at) = (parts.next()?.to_owned(), parts.next()?.parse().ok()?);
        Some(Linear { hash, authored: at, subject: parts.next().unwrap_or_default().to_owned() })
    };
    Ok(listed.lines().filter_map(read).collect())
}

/// 現在套得上去嗎：沒有停在一半的操作，也沒有沒 commit 的改動（沒追蹤的檔案不算）
///
/// # Errors
///
/// 兩者之一，或 git 失敗。
pub fn ready(top: &Path) -> Outcome {
    idle(top)?;
    if !git(top, &["--no-optional-locks", "status", "--porcelain", "--untracked-files=no"])?.is_empty() {
        return refused(tr("There are uncommitted changes; commit or stash them first"));
    }
    Ok(())
}

/// 把 `commits`（舊的在前）套到目前分支，一次一個指令做完，放棄時整批回到原本；revert 從新的開始。
/// merge 的跟第一個父節點比。有衝突就停在那裡，不自動解；套上去什麼都沒有的整個放棄
///
/// # Errors
///
/// 沒有這個 commit、有操作停在一半、有沒 commit 的改動、有衝突、早就套過，或 git 失敗。
pub fn apply(top: &Path, how: Apply, commits: &[String]) -> Outcome {
    ready(top)?;
    let mut found = Vec::new();
    for hash in commits {
        let commit =
            commit_of(top, hash).ok_or_else(|| Problem::Refused(trf!("There is no commit {commit}", commit = hash)))?;
        found.push(commit);
    }
    let merge = found.iter().any(|one| is_merge(top, one));
    if merge && found.len() > 1 {
        return refused(tr("A merge commit can only be applied by itself"));
    }
    let mut args = match how {
        Apply::CherryPick => vec!["cherry-pick"],
        Apply::Revert => {
            found.reverse();
            vec!["revert", "--no-edit"]
        }
    };
    if merge {
        args.extend(["-m", "1"]);
    }
    args.extend(found.iter().map(String::as_str));
    let before = commit_of(top, "HEAD");
    let started = run(top, &args, &[], None)?;
    let output = skip_empty(top, started)?;
    // 空的只寫在 stdout；沒追蹤的檔案擋住之類的也不會動 `HEAD`，但寫在 stderr
    let empty = output.status.success() || output.stderr.is_empty();
    match unfinished(top) {
        Some(operation @ (Operation::CherryPick | Operation::Revert)) => stopped(top, operation, &output),
        _ if empty && commit_of(top, "HEAD") == before && nothing_to_apply(top) => refused(match how {
            Apply::CherryPick => tr("Those changes are already on this branch; nothing was changed"),
            Apply::Revert => tr("Those changes are already undone on this branch; nothing was changed"),
        }),
        _ if output.status.success() => Ok(()),
        _ => checked(&output, "git ").map(drop),
    }
}

/// 排在最前面、還沒做完的那一個
fn waiting(top: &Path) -> Option<String> {
    let head = ["CHERRY_PICK_HEAD", "REVERT_HEAD"].iter().find_map(|name| commit_of(top, name));
    head.or_else(|| {
        let todo = git(top, &["rev-parse", "--git-path", "sequencer/todo"]).ok()?;
        fs::read_to_string(top.join(todo)).ok()?.lines().next().map(str::to_owned)
    })
}

/// 好幾個裡有的早就在了：跳過它接著做，直到做完、遇到衝突或別的原因。`output` 是剛才那次 git 的結果，回傳最後一次的
fn skip_empty(top: &Path, mut output: Output) -> Outcome<Output> {
    while let Some(operation @ (Operation::CherryPick | Operation::Revert)) = unfinished(top) {
        let marked = ["CHERRY_PICK_HEAD", "REVERT_HEAD"].iter().any(|name| commit_of(top, name).is_some());
        // 多個 revert 裡空的那一個沒有 `REVERT_HEAD`，這時 git 什麼都沒寫到 stderr
        let stuck = !output.status.success() && (marked || output.stderr.is_empty()) && nothing_to_apply(top);
        let Some(before) = waiting(top).filter(|_| stuck) else {
            break;
        };
        output = run(top, &[operation.command(), "--skip"], &[], None)?;
        if waiting(top).is_some_and(|now| now == before) {
            break;
        }
    }
    Ok(output)
}

/// 衝突解好、暫存之後接著做完 cherry-pick 或 revert；解完跟原本一樣（沒有東西可以 commit）的那一個跳過
///
/// # Errors
///
/// 還有衝突、下一個又衝突，或 git 失敗。
pub fn resume(top: &Path, operation: Operation) -> Outcome {
    let marked = ["CHERRY_PICK_HEAD", "REVERT_HEAD"].iter().any(|name| commit_of(top, name).is_some());
    let how = if marked && nothing_to_apply(top) { "--skip" } else { "--continue" };
    let started = run(top, &["-c", "core.editor=true", operation.command(), how], &[], None)?;
    let output = skip_empty(top, started)?;
    match unfinished(top) {
        Some(left @ (Operation::CherryPick | Operation::Revert)) => stopped(top, left, &output),
        _ if output.status.success() => Ok(()),
        _ => checked(&output, "git ").map(drop),
    }
}

/// cherry-pick、revert 沒做完：是衝突，還是別的原因（例如 hook 擋下 commit）
fn stopped(top: &Path, operation: Operation, output: &Output) -> Outcome {
    if !git(top, &["diff", "--name-only", "--diff-filter=U"])?.is_empty() {
        return refused(&trf!(
            "There are conflicts, so the {operation} stopped halfway. Resolve them, stage the files and continue (or let an agent do it), or abort it",
            operation = operation.command()
        ));
    }
    checked(output, "git ").map(drop)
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

    use super::{Apply, amend, apply, idle, restore, resume, undo};
    use crate::sync::{self, Operation, unfinished};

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

    fn pick(top: &Path, how: Apply, commits: &[&str]) -> Result<(), String> {
        let commits: Vec<String> = commits.iter().map(|&one| one.to_owned()).collect();
        apply(top, how, &commits).map_err(|problem| problem.to_string())
    }

    #[test]
    fn a_conflict_stops_halfway_and_can_be_abandoned_or_continued() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path();
        prepare(top);
        save(top, "one\n");
        let second = save(top, "two\n");
        pick(top, Apply::Revert, &[&second]).unwrap();
        assert_eq!(fs::read_to_string(top.join("a.txt")).unwrap(), "one\n");
        save(top, "three\n");
        fs::write(top.join("mine.txt"), "mine").unwrap();
        let head = git(top, &["rev-parse", "HEAD"]);
        assert!(pick(top, Apply::Revert, &[&second]).unwrap_err().contains("conflicts"));
        assert_eq!(unfinished(top), Some(Operation::Revert));
        assert!(idle(top).unwrap_err().to_string().contains("unfinished"));
        sync::abort(top).unwrap();
        idle(top).unwrap();
        assert_eq!(
            (git(top, &["rev-parse", "HEAD"]), git(top, &["status", "--porcelain"])),
            (head, "?? mine.txt".to_owned())
        );
        assert!(pick(top, Apply::Revert, &["nope"]).unwrap_err().contains("no commit"));

        // merge 的跟第一個父節點比
        git(top, &["checkout", "-q", "-b", "side", "HEAD^"]);
        git(top, &["add", "mine.txt"]);
        git(top, &["commit", "-qm", "side"]);
        git(top, &["checkout", "-q", "main"]);
        git(top, &["merge", "-q", "--no-edit", "side"]);
        pick(top, Apply::Revert, &["HEAD"]).unwrap();
        assert!(!top.join("mine.txt").exists());
    }

    #[test]
    fn several_commits_go_on_in_order_and_back_in_reverse() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path().join("main");
        fs::create_dir_all(&top).unwrap();
        prepare(&top);
        save(&top, "base\n");
        git(&top, &["checkout", "-q", "-b", "side"]);
        let commits = [save(&top, "base\none\n"), save(&top, "base\none\ntwo\n")];
        let commits = [commits[0].as_str(), commits[1].as_str()];
        // 放在另一個 worktree 做：狀態檔不在 `.git` 底下
        git(&top, &["worktree", "add", "-q", "-b", "work", "../linked", "main"]);
        let linked = root.path().join("linked");
        pick(&linked, Apply::CherryPick, &commits).unwrap();
        let read = || fs::read_to_string(linked.join("a.txt")).unwrap();
        assert_eq!(read(), "base\none\ntwo\n");
        // 早就在了：整個放棄，不停在一半
        assert!(pick(&linked, Apply::CherryPick, &commits[1..]).unwrap_err().contains("already on this branch"));
        assert_eq!(unfinished(&linked), None);
        pick(&linked, Apply::Revert, &commits).unwrap();
        assert_eq!(read(), "base\n");
        assert!(pick(&linked, Apply::Revert, &commits[..1]).unwrap_err().contains("already undone"));
        assert_eq!(unfinished(&linked), None);
        // 第一個早就在了：跳過它，第二個照做
        pick(&linked, Apply::CherryPick, &commits[..1]).unwrap();
        pick(&linked, Apply::CherryPick, &commits).unwrap();
        assert_eq!((read(), unfinished(&linked)), ("base\none\ntwo\n".to_owned(), None));
        pick(&linked, Apply::Revert, &commits).unwrap();
        assert_eq!(read(), "base\n");
        fs::write(linked.join("a.txt"), "dirty").unwrap();
        assert!(pick(&linked, Apply::CherryPick, &commits).unwrap_err().contains("uncommitted"));

        // 第一個就衝突：解好、暫存、繼續，第二個接著做
        git(&linked, &["checkout", "-q", "a.txt"]);
        save(&linked, "mine\n");
        assert!(pick(&linked, Apply::CherryPick, &commits).unwrap_err().contains("conflicts"));
        assert_eq!(unfinished(&linked), Some(Operation::CherryPick));
        fs::write(linked.join("a.txt"), "base\none\n").unwrap();
        git(&linked, &["add", "a.txt"]);
        resume(&linked, Operation::CherryPick).unwrap();
        assert_eq!((unfinished(&linked), read()), (None, "base\none\ntwo\n".to_owned()));

        // 自己 commit 解完的衝突：`CHERRY_PICK_HEAD` 沒了，剩下的還在排隊
        git(&linked, &["reset", "-q", "--hard", "HEAD~2"]);
        assert_eq!(read(), "mine\n");
        assert!(pick(&linked, Apply::CherryPick, &commits).unwrap_err().contains("conflicts"));
        fs::write(linked.join("a.txt"), "base\none\n").unwrap();
        git(&linked, &["commit", "-qam", "solved"]);
        assert_eq!(unfinished(&linked), Some(Operation::CherryPick));
        resume(&linked, Operation::CherryPick).unwrap();
        assert_eq!(unfinished(&linked), None);
    }

    #[test]
    fn what_is_already_there_is_skipped_and_what_is_in_the_way_is_not() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path();
        prepare(top);
        save(top, "base\n");
        let add = |name: &str| {
            fs::write(top.join(name), name).unwrap();
            git(top, &["add", name]);
            git(top, &["commit", "-qm", name]);
            git(top, &["rev-parse", "HEAD"])
        };
        let commits = [add("one"), add("two")];
        let commits = [commits[0].as_str(), commits[1].as_str()];
        // 最新的已經收回過：跳過它，前一個照收
        pick(top, Apply::Revert, &commits[1..]).unwrap();
        pick(top, Apply::Revert, &commits).unwrap();
        assert!(!top.join("one").exists() && !top.join("two").exists());
        assert_eq!(unfinished(top), None);
        // 沒追蹤的檔案擋著：照 git 的原因說，不當成早就在了
        fs::write(top.join("one"), "mine").unwrap();
        let refused = pick(top, Apply::CherryPick, &commits[..1]).unwrap_err();
        assert!(!refused.contains("already") && refused.contains("untracked"), "{refused}");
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
