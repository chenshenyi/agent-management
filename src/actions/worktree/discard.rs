//! 捨棄還沒暫存的改動：現在的檔案先收進一個資料夾移到垃圾桶，成功了才把檔案還原，所以找得回來。
//! 已暫存的內容、有衝突的檔案、裡面別的 repo 都不動。

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use jiff::Timestamp;

use crate::actions::Context;
use crate::actions::fileops::move_to_trash;
use crate::actions::inspect::{Target, status};
use crate::system::clock::for_name;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trn;
use am_explorer::git::changes::{Change, Status};
use am_git::rewrite;

/// `paths`（相對 repo 根目錄，可以是資料夾；空的是全部）裡能捨棄的檔案
///
/// # Errors
///
/// 不是 repo、git 失敗，或裡面沒有能捨棄的改動。
pub fn preview(target: &Target, paths: &[String]) -> Outcome<Vec<Change>> {
    let top = target.repository()?;
    let wanted = |path: &str| {
        paths.is_empty()
            || paths.iter().any(|one| {
                let rest = path.strip_prefix(one.trim_end_matches('/'));
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
    };
    let possible = |one: &Change| {
        let known = matches!(one.unstaged, Some(Status::Untracked | Status::Modified | Status::Deleted));
        // 子模組與還沒追蹤的巢狀 repo 是資料夾
        known && !fs::symlink_metadata(top.join(&one.path)).is_ok_and(|found| found.is_dir())
    };
    let found: Vec<Change> =
        status(target)?.changes.into_iter().filter(|one| possible(one) && wanted(&one.path)).collect();
    if found.is_empty() {
        return Err(Problem::Refused(tr("There are no unstaged changes to discard here").to_owned()));
    }
    Ok(found)
}

fn copy(from: &Path, to: &Path) -> Outcome {
    let failed = |error| Problem::io(tr("copy"), from, &error);
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|error| Problem::io(tr("create"), parent, &error))?;
    }
    if from.is_symlink() {
        return fs::read_link(from).and_then(|place| symlink(place, to)).map_err(failed);
    }
    fs::copy(from, to).map(drop).map_err(failed)
}

/// 新檔案刪掉之後空了的資料夾一起拿掉
fn remove(top: &Path, path: &str) -> Outcome {
    let file = top.join(path);
    fs::remove_file(&file).map_err(|error| Problem::io(tr("delete"), &file, &error))?;
    let above = file.ancestors().skip(1).take_while(|folder| *folder != top);
    // 不是空的就停
    above.take_while(|folder| fs::remove_dir(folder).is_ok()).for_each(drop);
    Ok(())
}

fn discard_into(top: &Path, files: &[Change], backup: &Path, trash: impl FnOnce(&Path) -> Outcome) -> Outcome {
    let present = files.iter().filter(|one| one.unstaged != Some(Status::Deleted));
    let mut saved = false;
    for one in present {
        copy(&top.join(&one.path), &backup.join(&one.path))?;
        saved = true;
    }
    if saved {
        trash(backup)?;
    }
    let (added, tracked): (Vec<_>, Vec<_>) = files.iter().partition(|one| one.unstaged == Some(Status::Untracked));
    let tracked: Vec<String> = tracked.into_iter().map(|one| one.path.clone()).collect();
    rewrite::restore(top, &tracked)?;
    added.into_iter().try_for_each(|one| remove(top, &one.path))
}

/// 捨棄 `files`（[`preview`] 列出來的）
///
/// # Errors
///
/// 複製或移到垃圾桶失敗（什麼都還沒改），或 git 失敗。
pub fn discard(context: &Context, target: &Target, files: &[Change]) -> Outcome<String> {
    let top = target.repository()?;
    let name = top.file_name().unwrap_or_default().to_string_lossy();
    let now = for_name(Timestamp::now().as_second());
    let backup = context.local.cache().join("discarded").join(format!("{name} {now}"));
    discard_into(top, files, &backup, move_to_trash)?;
    Ok(trn!(
        count = files.len(),
        "Discarded changes to {count} file; what was in it is in the Trash"
            | "Discarded changes to {count} files; what was in them is in the Trash"
    ))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use super::{discard_into, preview};
    use crate::actions::inspect::Target;
    use am_core::problem::Problem;

    fn git(top: &Path, args: &[&str]) {
        let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
        assert!(Command::new("git").arg("-C").arg(top).args(who).args(args).status().unwrap().success(), "{args:?}");
    }

    #[test]
    fn only_unstaged_changes_go_and_a_copy_is_made_first() {
        let root = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(root.path()).unwrap().join("repo");
        fs::create_dir_all(top.join("new/deep")).unwrap();
        let write = |name: &str, text: &str| fs::write(top.join(name), text).unwrap();
        let read = |name: &str| fs::read_to_string(top.join(name)).ok();
        git(&top, &["init", "-q"]);
        for name in ["part.txt", "gone.txt", "*.txt", "staged.txt"] {
            write(name, "one");
        }
        git(&top, &["add", "."]);
        git(&top, &["commit", "-qm", "one"]);
        write("part.txt", "staged");
        write("staged.txt", "staged");
        git(&top, &["add", "part.txt", "staged.txt"]);
        write("part.txt", "later");
        write("*.txt", "two");
        write("new/deep/a b.txt", "new");
        fs::remove_file(top.join("gone.txt")).unwrap();
        git(&top, &["init", "-q", "nested"]);
        fs::write(top.join("nested/inner.txt"), "inner").unwrap();

        let target = Target::open(&top).unwrap();
        let paths = |wanted: &[&str]| {
            let wanted: Vec<String> = wanted.iter().map(|one| (*one).to_owned()).collect();
            preview(&target, &wanted).map(|all| all.into_iter().map(|one| one.path).collect::<Vec<_>>())
        };
        assert_eq!(paths(&["new"]).unwrap(), ["new/deep/a b.txt"]);
        assert_eq!(paths(&["*.txt"]).unwrap(), ["*.txt"]);
        assert!(paths(&["staged.txt"]).unwrap_err().to_string().contains("no unstaged changes"));
        let all = preview(&target, &[]).unwrap();
        assert_eq!(all.len(), 4, "{all:?}");

        // 收不進垃圾桶就什麼都不改
        let backup = root.path().join("backup");
        let refused = discard_into(&top, &all, &backup, |_| Err(Problem::Refused("full".to_owned())));
        assert!(refused.is_err() && read("part.txt").as_deref() == Some("later"));
        fs::remove_dir_all(&backup).unwrap();

        discard_into(&top, &all, &backup, |_| Ok(())).unwrap();
        assert_eq!((read("part.txt").as_deref(), read("staged.txt").as_deref()), (Some("staged"), Some("staged")));
        assert_eq!((read("*.txt").as_deref(), read("gone.txt").as_deref()), (Some("one"), Some("one")));
        assert!(!top.join("new").exists() && top.join("nested/inner.txt").exists());
        assert_eq!(fs::read_to_string(backup.join("part.txt")).unwrap(), "later");
        assert_eq!(fs::read_to_string(backup.join("new/deep/a b.txt")).unwrap(), "new");
    }
}
