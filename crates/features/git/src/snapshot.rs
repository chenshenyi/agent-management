//! 送出訊息前的快照：用暫存的 index 把整個工作目錄（含未追蹤的、不含 `.gitignore` 忽略的）寫成一個 commit，
//! 記在 `refs/agent-management/<session id>/<序號>`；不動 index、分支與工作目錄。

use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};

use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

const REF_ROOT: &str = "refs/agent-management";
pub(crate) const IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "Agent Management"),
    ("GIT_AUTHOR_EMAIL", "noreply@invalid"),
    ("GIT_COMMITTER_NAME", "Agent Management"),
    ("GIT_COMMITTER_EMAIL", "noreply@invalid"),
];

/// 一份快照
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub hash: String,
    pub tree: String,
    /// 建立的時間（秒）
    pub seconds: i64,
    /// 完整的訊息：第一行是標題
    pub message: String,
}

pub(crate) fn git(top: &Path, environment: &[(&str, &OsStr)], args: &[&str]) -> Outcome<String> {
    let failed = |error| Problem::io(tr("run git in"), top, &error);
    let output = paths::command("git")
        .arg("-C")
        .arg(top)
        .args(["--no-optional-locks", "-c", "commit.gpgsign=false"])
        .args(args)
        .envs(environment.iter().copied())
        .output()
        .map_err(failed)?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(Problem::Fatal(trf!("git {args} failed: {detail}", args = args.join(" "), detail = detail.trim())));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end().to_owned())
}

/// 把整個工作目錄放進暫存的 index，帶著指到它的環境變數做一件事。從真的 index 複製來，沒變的檔案不必重算
pub(crate) fn staged<T>(top: &Path, scratch: &Path, work: impl FnOnce(&[(&str, &OsStr)]) -> Outcome<T>) -> Outcome<T> {
    // 分頁在背景重讀的同時可能正在送訊息，各用各的檔案
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    fs::create_dir_all(scratch).map_err(|error| Problem::io(tr("create"), scratch, &error))?;
    let index = scratch.join(format!("index-{}-{}", process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
    let real = git(top, &[], &["rev-parse", "--git-path", "index"])?;
    drop(fs::copy(top.join(real), &index));
    let environment = [("GIT_INDEX_FILE", index.as_os_str())];
    let done = git(top, &environment, &["add", "-A"]).and_then(|_| work(&environment));
    drop(fs::remove_file(&index));
    done
}

/// 現在工作目錄的內容寫成一棵 tree
///
/// # Errors
///
/// 建不了暫存資料夾，或 git 失敗。
pub fn working_tree(top: &Path, scratch: &Path) -> Outcome<String> {
    staged(top, scratch, |environment| git(top, environment, &["write-tree"]))
}

/// 這個 session 的全部快照，舊的在前
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn list(top: &Path, id: &str) -> Outcome<Vec<Snapshot>> {
    // for-each-ref 不展開 `%x1f`，分隔字元直接寫進格式
    let format = "--format=%(objectname)\u{1f}%(tree)\u{1f}%(committerdate:unix)\u{1f}%(contents)\u{1e}";
    let output = git(top, &[], &["for-each-ref", "--sort=refname", format, &format!("{REF_ROOT}/{id}")])?;
    Ok(output
        .split('\u{1e}')
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').splitn(4, '\u{1f}');
            Some(Snapshot {
                hash: fields.next()?.to_owned(),
                tree: fields.next()?.to_owned(),
                seconds: fields.next()?.parse().ok()?,
                message: fields.next()?.trim_end().to_owned(),
            })
        })
        .collect())
}

/// 存一份現在的快照；回傳新的 commit
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn take(top: &Path, scratch: &Path, id: &str, message: &str) -> Outcome<String> {
    let tree = working_tree(top, scratch)?;
    let environment = IDENTITY.map(|(name, value)| (name, OsStr::new(value)));
    let hash = git(top, &environment, &["commit-tree", &tree, "-m", message])?;
    let next = list(top, id)?.len() + 1;
    git(top, &[], &["update-ref", &format!("{REF_ROOT}/{id}/{next:06}"), &hash])?;
    Ok(hash)
}

/// 刪掉這個 session 的全部快照；`top` 可以是同一個 repo 的任何一個 checkout
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn delete(top: &Path, id: &str) -> Outcome {
    let names = git(top, &[], &["for-each-ref", "--format=%(refname)", &format!("{REF_ROOT}/{id}")])?;
    for name in names.lines() {
        git(top, &[], &["update-ref", "-d", name])?;
    }
    Ok(())
}

/// 「從 `parent` 到 `tree`」的改動寫成一個 commit，讓一般的 commit 檢視直接用。
/// 時間固定成快照的時間，同樣的內容永遠是同一個 hash，不會越積越多
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn change(top: &Path, parent: &Snapshot, tree: &str) -> Outcome<String> {
    synthesize(top, &parent.hash, tree, parent.seconds, &parent.message)
}

/// 「從 `parent` 到 `tree`」寫成一個 commit；作者與時間固定，同樣的輸入永遠是同一個 hash
pub(crate) fn synthesize(top: &Path, parent: &str, tree: &str, seconds: i64, message: &str) -> Outcome<String> {
    let date = format!("@{seconds} +0000");
    let mut environment: Vec<(&str, &OsStr)> =
        IDENTITY.iter().map(|(name, value)| (*name, OsStr::new(*value))).collect();
    environment.extend([("GIT_AUTHOR_DATE", OsStr::new(&date)), ("GIT_COMMITTER_DATE", OsStr::new(&date))]);
    git(top, &environment, &["commit-tree", tree, "-p", parent, "-m", message])
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use super::{delete, list, take, working_tree};

    fn git(top: &Path, args: &[&str]) {
        assert!(Command::new("git").arg("-C").arg(top).args(args).status().unwrap().success(), "git {args:?}");
    }

    #[test]
    fn snapshots_capture_untracked_files_without_touching_the_repository() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path().join("repo");
        let scratch = root.path().join("scratch");
        fs::create_dir_all(&top).unwrap();
        git(&top, &["init", "-q"]);
        fs::write(top.join(".gitignore"), "ignored.txt\n").unwrap();
        fs::write(top.join("a.txt"), "one").unwrap();
        git(&top, &["add", "."]);
        git(&top, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);

        fs::write(top.join("new.txt"), "untracked").unwrap();
        fs::write(top.join("ignored.txt"), "x").unwrap();
        take(&top, &scratch, "s1", "第一則\n\n完整內容").unwrap();
        fs::write(top.join("a.txt"), "two").unwrap();
        take(&top, &scratch, "s1", "第二則").unwrap();

        let found = list(&top, "s1").unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].message, "第一則\n\n完整內容");
        let files = |tree: &str| {
            let output =
                Command::new("git").arg("-C").arg(&top).args(["ls-tree", "-r", "--name-only", tree]).output().unwrap();
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        assert!(files(&found[0].tree).contains("new.txt"), "未追蹤的檔案要進快照");
        assert!(!files(&found[0].tree).contains("ignored.txt"), "被忽略的不進快照");
        assert_ne!(found[0].tree, found[1].tree);
        assert_eq!(working_tree(&top, &scratch).unwrap(), found[1].tree);
        // 不動真的 index：a.txt 的改動仍然是「未暫存」
        let status = Command::new("git").arg("-C").arg(&top).args(["status", "--porcelain"]).output().unwrap();
        let status = String::from_utf8_lossy(&status.stdout);
        assert!(status.contains(" M a.txt") && status.contains("?? new.txt"), "{status}");

        take(&top, &scratch, "s2", "別的 session").unwrap();
        delete(&top, "s1").unwrap();
        assert_eq!(list(&top, "s1").unwrap(), []);
        assert_eq!(list(&top, "s2").unwrap().len(), 1, "別的 session 的快照要留著");
    }
}
