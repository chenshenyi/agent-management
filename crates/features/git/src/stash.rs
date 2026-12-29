//! 暫時收起來的改動（`git stash`）。同一個 repo 的 worktree 共用一份，`stash@{n}` 隨時會位移，所以一律用 commit 的 hash 指定。

use std::path::Path;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

use crate::changes::{checked, run, status};
use crate::commit_of;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stash {
    pub hash: String,
    /// 收起來的時間（Unix 秒）
    pub at: i64,
    pub message: String,
}

/// 有沒有收起來的
#[must_use]
pub fn any(top: &Path) -> bool {
    commit_of(top, "refs/stash").is_some()
}

/// 新的在前
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn list(top: &Path) -> Outcome<Vec<Stash>> {
    let output = run(top, &["stash", "list", "--format=%H%x1f%ct%x1f%gs"], &[], None)?;
    // git 先看有沒有再讀；最後一份剛好在中間被放回去或刪掉時，它會說找不到 `refs/stash`
    if !output.status.success() && String::from_utf8_lossy(&output.stderr).contains("refs/stash") && !any(top) {
        return Ok(Vec::new());
    }
    let listed = checked(&output, "git stash ")?;
    let one = |line: &str| {
        let mut fields = line.splitn(3, '\u{1f}');
        let (hash, at, message) = (fields.next()?, fields.next()?, fields.next()?);
        Some(Stash { hash: hash.to_owned(), at: at.parse().ok()?, message: message.to_owned() })
    };
    Ok(listed.lines().filter_map(one).collect())
}

/// 把沒 commit 的改動（含未追蹤的檔案）收起來，工作目錄回到最近的 commit
///
/// # Errors
///
/// 沒有改動，或 git 失敗。
pub fn save(top: &Path, message: &str) -> Outcome {
    if status(top)?.is_empty() {
        return Err(Problem::Refused(tr("No changes").to_owned()));
    }
    let mut args = vec!["stash", "push", "--quiet", "--include-untracked"];
    if !message.trim().is_empty() {
        args.extend(["-m", message.trim()]);
    }
    checked(&run(top, &args, &[], None)?, "git stash ").map(drop)
}

/// 現在排第幾個
fn position(top: &Path, hash: &str) -> Outcome<usize> {
    let gone = || Problem::Refused(tr("This stash is not there any more").to_owned());
    list(top)?.iter().position(|one| one.hash == hash).ok_or_else(gone)
}

/// 放回工作目錄，收起來的那一份留著。原本已暫存的盡量照舊
///
/// # Errors
///
/// 已經不在了、會蓋掉現在的改動，或有衝突（衝突留在檔案裡，收起來的那一份還在）。
pub fn apply(top: &Path, hash: &str) -> Outcome {
    position(top, hash)?;
    if run(top, &["stash", "apply", "--quiet", "--index", hash], &[], None)?.status.success() {
        return Ok(());
    }
    // 暫存的那部分放不回去時整個沒動過：改成全部當作沒暫存
    let output = run(top, &["stash", "apply", "--quiet", hash], &[], None)?;
    checked(&output, "git stash ").map(drop).map_err(|problem| {
        Problem::Refused(trf!("Could not put all of it back; the stash is kept. {problem}", problem))
    })
}

/// 丟掉一份
///
/// # Errors
///
/// 已經不在了，或 git 失敗。
pub fn drop_one(top: &Path, hash: &str) -> Outcome {
    let name = format!("stash@{{{}}}", position(top, hash)?);
    checked(&run(top, &["stash", "drop", "--quiet", &name], &[], None)?, "git stash ").map(drop)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use super::{any, apply, drop_one, list, save};

    fn git(top: &Path, args: &[&str]) -> String {
        let output = Command::new("git").arg("-C").arg(top).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}");
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    #[test]
    fn stashes_are_found_by_what_they_are_and_survive_conflicts() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path();
        let write = |name: &str, text: &str| fs::write(top.join(name), text).unwrap();
        let read = |name: &str| fs::read_to_string(top.join(name)).ok();
        for args in [&["init", "-q"][..], &["config", "user.name", "t"], &["config", "user.email", "t@t"]] {
            git(top, args);
        }
        write("a.txt", "one\n");
        git(top, &["add", "."]);
        git(top, &["commit", "-qm", "one"]);
        assert!(!any(top) && save(top, "x").unwrap_err().to_string().contains("No changes"));

        write("a.txt", "two\n");
        git(top, &["add", "."]);
        write("new.txt", "new");
        save(top, "first").unwrap();
        assert_eq!((read("a.txt").as_deref(), read("new.txt")), (Some("one\n"), None));
        let first = list(top).unwrap().remove(0);
        assert!(first.message.ends_with("first"), "{}", first.message);
        write("b.txt", "b");
        save(top, "").unwrap();

        // 前面多了一份，照樣放回指定的那一份；已暫存的還是已暫存
        apply(top, &first.hash).unwrap();
        assert_eq!((read("a.txt").as_deref(), read("new.txt").as_deref()), (Some("two\n"), Some("new")));
        assert!(git(top, &["status", "--porcelain"]).contains("M  a.txt"));
        assert_eq!(list(top).unwrap().len(), 2);

        // 跟後來的 commit 衝突：說出來，那一份留著
        fs::remove_file(top.join("new.txt")).unwrap();
        write("a.txt", "three\n");
        git(top, &["commit", "-qam", "three"]);
        assert!(apply(top, &first.hash).unwrap_err().to_string().contains("the stash is kept"));
        assert_eq!(list(top).unwrap().len(), 2);
        drop_one(top, &first.hash).unwrap();
        assert!(drop_one(top, &first.hash).unwrap_err().to_string().contains("not there any more"));
        assert_eq!(list(top).unwrap().len(), 1);
    }
}
