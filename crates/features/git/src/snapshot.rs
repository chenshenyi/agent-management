//! 送出訊息前的快照：用暫存的 index 把整個工作目錄（含未追蹤的、不含 `.gitignore` 忽略的）寫成一個 commit，
//! 記在 `refs/agent-management/<session id>/<序號>`；不動 index、分支與工作目錄。

use std::collections::BTreeSet;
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

/// 帶著指到暫存 index 的環境變數做一件事；暫存的從真的 index 複製來，沒變的檔案不必重算
fn scratch_index<T>(top: &Path, scratch: &Path, work: impl FnOnce(&[(&str, &OsStr)]) -> Outcome<T>) -> Outcome<T> {
    // 分頁在背景重讀的同時可能正在送訊息，各用各的檔案
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    fs::create_dir_all(scratch).map_err(|error| Problem::io(tr("create"), scratch, &error))?;
    let index = scratch.join(format!("index-{}-{}", process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
    let real = git(top, &[], &["rev-parse", "--git-path", "index"])?;
    drop(fs::copy(top.join(real), &index));
    let done = work(&[("GIT_INDEX_FILE", index.as_os_str())]);
    drop(fs::remove_file(&index));
    done
}

/// 把整個工作目錄放進暫存的 index 之後做一件事
pub(crate) fn staged<T>(top: &Path, scratch: &Path, work: impl FnOnce(&[(&str, &OsStr)]) -> Outcome<T>) -> Outcome<T> {
    scratch_index(top, scratch, |environment| {
        git(top, environment, &["add", "-A"])?;
        work(environment)
    })
}

/// 一個 checkout 裡還沒 commit 的改動，可以放到停在同一個 commit 的另一個 checkout
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uncommitted {
    pub head: String,
    /// 工作目錄的內容（含未追蹤的、不含忽略的）與已暫存的內容，各一棵 tree
    pub worktree: String,
    pub index: String,
    /// 有改動的檔案數
    pub files: usize,
    /// 裡面的子模組與別的 repo：它們的內容帶不過去
    pub nested: Vec<String>,
}

/// 讀出未 commit 的改動；`top` 裡什麼都不動
///
/// # Errors
///
/// 還沒有 commit、有衝突還沒解（`Refused`），或 git 失敗。
pub fn uncommitted(top: &Path, scratch: &Path) -> Outcome<Uncommitted> {
    let head = crate::commit_of(top, "HEAD")
        .ok_or_else(|| Problem::Refused(tr("There are no commits yet").to_owned()))?;
    if !git(top, &[], &["ls-files", "--unmerged"])?.is_empty() {
        return Err(Problem::Refused(tr("There are unresolved conflicts here; resolve them first").to_owned()));
    }
    let worktree = working_tree(top, scratch)?;
    let index = scratch_index(top, scratch, |environment| git(top, environment, &["write-tree"]))?;
    let mut files = BTreeSet::new();
    let mut nested = BTreeSet::new();
    for tree in [&worktree, &index] {
        let raw = git(top, &[], &["diff-tree", "-r", "-z", "--raw", "--no-renames", &head, tree])?;
        let mut parts = raw.split('\0');
        while let (Some(about), Some(path)) = (parts.next(), parts.next()) {
            // `:<舊模式> <新模式> …`；160000 是裡面的另一個 repo
            let inside = about.trim_start_matches(':').split(' ').take(2).any(|mode| mode == "160000");
            if inside { &mut nested } else { &mut files }.insert(path.to_owned());
        }
    }
    Ok(Uncommitted { head, worktree, index, files: files.len(), nested: nested.into_iter().collect() })
}

/// 放到剛開好、停在 `changes.head` 的 checkout：工作目錄與暫存區都變成原本的樣子
///
/// # Errors
///
/// `top` 不在那個 commit（`Refused`）、位置上已經有別的檔案，或 git 失敗。
pub fn carry(top: &Path, changes: &Uncommitted) -> Outcome {
    if crate::commit_of(top, "HEAD").as_ref() != Some(&changes.head) {
        return Err(Problem::Refused(tr("The new worktree does not start from the same commit").to_owned()));
    }
    git(top, &[], &["read-tree", "-m", "-u", &changes.head, &changes.worktree])?;
    git(top, &[], &["read-tree", &changes.index])?;
    // 有改動時結束碼不是 0；只是更新 index 記的檔案狀態
    drop(git(top, &[], &["update-index", "-q", "--refresh"]));
    Ok(())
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

    use super::{carry, delete, list, take, uncommitted, working_tree};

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

    #[test]
    fn uncommitted_changes_move_to_another_checkout_as_they_were() {
        let root = tempfile::tempdir().unwrap();
        let (top, scratch, other) = (root.path().join("repo"), root.path().join("scratch"), root.path().join("other"));
        fs::create_dir_all(&top).unwrap();
        git(&top, &["init", "-q"]);
        for (name, text) in [(".gitignore", "*.log\n"), ("a.txt", "one"), ("gone.txt", "gone"), ("moved.txt", "m")] {
            fs::write(top.join(name), text).unwrap();
        }
        git(&top, &["add", "."]);
        git(&top, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
        let read = |place: &Path, args: &[&str]| {
            let output = Command::new("git").arg("-C").arg(place).args(args).output().unwrap();
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        assert_eq!(uncommitted(&top, &scratch).unwrap().files, 0);

        // 暫存之後又改、只暫存、只在工作目錄、新檔、暫存後刪掉、刪除、改名、忽略的
        fs::write(top.join("a.txt"), "two").unwrap();
        git(&top, &["add", "a.txt"]);
        fs::write(top.join("a.txt"), "three").unwrap();
        fs::write(top.join("新 檔.txt"), "new").unwrap();
        fs::write(top.join("staged.txt"), "s").unwrap();
        git(&top, &["add", "staged.txt"]);
        fs::write(top.join("half.txt"), "h").unwrap();
        git(&top, &["add", "half.txt"]);
        fs::remove_file(top.join("half.txt")).unwrap();
        fs::remove_file(top.join("gone.txt")).unwrap();
        git(&top, &["mv", "moved.txt", "renamed.txt"]);
        fs::write(top.join("no.log"), "ignored").unwrap();
        let state = |place: &Path| {
            let status = read(place, &["status", "--porcelain", "--untracked-files=all"]);
            (status, read(place, &["ls-files", "-s"]))
        };
        let before = state(&top);

        let changes = uncommitted(&top, &scratch).unwrap();
        assert_eq!((changes.files, changes.nested.len()), (7, 0));
        git(&top, &["worktree", "add", "-q", "-b", "other", other.to_str().unwrap(), &changes.head]);
        carry(&other, &changes).unwrap();
        assert_eq!(state(&other), before);
        assert_eq!(fs::read_to_string(other.join("a.txt")).unwrap(), "three");
        assert!(!other.join("no.log").exists() && !other.join("gone.txt").exists());
        assert_eq!(state(&top), before, "原本的不動");

        git(&other, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qam", "moved on"]);
        assert!(carry(&other, &changes).unwrap_err().to_string().contains("same commit"));
    }
}
