//! 把工作目錄還原成某一份快照：先列出會變的檔案，確認之後存一份現在的快照，再換掉檔案。
//! 只動工作目錄；分支、index 與被忽略的檔案都不動。

use std::fs;
use std::path::Path;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

use crate::snapshot::{Snapshot, git, staged, take, working_tree};

/// 子模組與裡面別的 repo：快照只記得它的 commit，還原不了內容
const NESTED_REPOSITORY: &str = "160000";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 之後才刪掉的，會回來
    Returned,
    Changed,
    /// 之後才新增的，會刪掉
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    /// 現在的工作目錄；真的還原時要還是這一棵
    pub current: String,
    pub files: Vec<(Kind, String)>,
}

/// `git diff-tree --raw -z` 的一筆：`:<舊模式> <新模式> <舊> <新> <狀態>` 接著路徑
fn parse(raw: &str) -> Vec<(Kind, String)> {
    let mut parts = raw.split('\0');
    let mut files = Vec::new();
    while let (Some(about), Some(path)) = (parts.next(), parts.next()) {
        let fields: Vec<&str> = about.trim_start_matches(':').split(' ').collect();
        if fields.iter().take(2).any(|mode| *mode == NESTED_REPOSITORY) {
            continue;
        }
        let kind = match fields.last().copied() {
            Some("A") => Kind::Returned,
            Some("D") => Kind::Deleted,
            _ => Kind::Changed,
        };
        files.push((kind, path.to_owned()));
    }
    files
}

/// 要找回的檔案的位置被快照看不到的東西占著（被忽略的檔案，例：後來才加進 `.gitignore` 的 `.env`）。
/// git 會直接蓋掉，所以自己先擋
pub(crate) fn occupied(top: &Path, path: &str) -> bool {
    let file = Path::new(path);
    file.ancestors().filter(|part| !part.as_os_str().is_empty()).any(|part| {
        let found = fs::symlink_metadata(top.join(part));
        found.is_ok_and(|one| part == file || !one.is_dir())
    })
}

/// 從 `current` 換到 `target` 會動到哪些檔案；會蓋掉快照看不到的東西就拒絕
fn difference(top: &Path, current: &str, target: &Snapshot) -> Outcome<Vec<(Kind, String)>> {
    let raw = git(top, &[], &["diff-tree", "-r", "-z", "--raw", "--no-renames", current, &target.tree])?;
    let files = parse(&raw);
    if let Some((_, path)) = files.iter().find(|(kind, path)| *kind == Kind::Returned && occupied(top, path)) {
        return Err(Problem::Refused(trf!(
            "{path} would be overwritten, and no snapshot has what is in it now; move it away first",
            path
        )));
    }
    Ok(files)
}

/// 還原到 `target` 會動到哪些檔案；什麼都不改
///
/// # Errors
///
/// 會蓋掉被忽略的檔案，或 git 失敗。
pub fn preview(top: &Path, scratch: &Path, target: &Snapshot) -> Outcome<Preview> {
    let current = working_tree(top, scratch)?;
    Ok(Preview { files: difference(top, &current, target)?, current })
}

/// 還原。先存一份現在的快照（存不起來就不動），訊息是 `message`。
/// 工作目錄跟看預覽的時候（`expected`）不一樣就拒絕
///
/// # Errors
///
/// 檔案在預覽之後變了、會蓋掉被忽略的檔案，或 git 失敗。
pub fn apply(top: &Path, scratch: &Path, (id, message): (&str, &str), expected: &str, target: &Snapshot) -> Outcome {
    let moved = || {
        Err(Problem::Refused(tr("The files changed after the list was made; look at the new list first").to_owned()))
    };
    if working_tree(top, scratch)? != expected {
        return moved();
    }
    take(top, scratch, id, message)?;
    staged(top, scratch, |environment| {
        // 存快照的期間也可能有人在改
        if git(top, environment, &["write-tree"])? != expected {
            return moved();
        }
        difference(top, expected, target)?;
        // 暫存的 index 記得每個檔案的狀態：再晚一步才改的檔案，git 會整個拒絕而不是蓋掉
        git(top, environment, &["read-tree", "-m", "-u", expected, &target.tree]).map(drop)
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use super::{Kind, apply, parse, preview};
    use crate::snapshot::{list, take, working_tree};

    fn git(top: &Path, args: &[&str]) -> String {
        let output = Command::new("git").arg("-C").arg(top).args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?}");
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    #[test]
    fn nested_repositories_are_not_listed() {
        let raw = ":100644 100644 a b M\0a.txt\0:160000 160000 a b M\0sub\0:000000 100644 0 b A\0b c.txt\0";
        assert_eq!(parse(raw), [(Kind::Changed, "a.txt".to_owned()), (Kind::Returned, "b c.txt".to_owned())]);
    }

    #[test]
    fn restoring_changes_only_the_files_and_can_be_undone() {
        let root = tempfile::tempdir().unwrap();
        let (top, scratch) = (root.path().join("repo"), root.path().join("scratch"));
        let file = |name: &str| fs::read_to_string(top.join(name)).ok();
        let write = |name: &str, text: &str| fs::write(top.join(name), text).unwrap();
        fs::create_dir_all(&top).unwrap();
        git(&top, &["init", "-q"]);
        write(".gitignore", "*.log\n");
        write("a.txt", "one");
        write("gone.txt", "gone");
        git(&top, &["add", "."]);
        git(&top, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
        take(&top, &scratch, "s", "第一問").unwrap();

        write("a.txt", "two");
        git(&top, &["add", "a.txt"]);
        write("a.txt", "three");
        fs::create_dir_all(top.join("新")).unwrap();
        write("新/new file.txt", "new");
        write("keep.log", "log");
        fs::remove_file(top.join("gone.txt")).unwrap();
        let (head, index) = (git(&top, &["rev-parse", "HEAD"]), git(&top, &["ls-files", "-s"]));

        let first = list(&top, "s").unwrap().remove(0);
        let seen = preview(&top, &scratch, &first).unwrap();
        let mut kinds: Vec<_> = seen.files.iter().map(|(kind, path)| (path.as_str(), *kind)).collect();
        kinds.sort_unstable_by_key(|(path, _)| *path);
        let expected = [("a.txt", Kind::Changed), ("gone.txt", Kind::Returned), ("新/new file.txt", Kind::Deleted)];
        assert_eq!(kinds, expected);

        // 看過清單之後又改了：不動，也不留下多的快照
        write("a.txt", "four");
        assert!(apply(&top, &scratch, ("s", "還原前"), &seen.current, &first).is_err());
        assert_eq!((file("a.txt").as_deref(), list(&top, "s").unwrap().len()), (Some("four"), 1));

        let again = preview(&top, &scratch, &first).unwrap();
        apply(&top, &scratch, ("s", "還原前"), &again.current, &first).unwrap();
        assert_eq!((file("a.txt").as_deref(), file("gone.txt").as_deref()), (Some("one"), Some("gone")));
        assert_eq!((file("新/new file.txt"), file("keep.log").as_deref()), (None, Some("log")));
        assert_eq!((git(&top, &["rev-parse", "HEAD"]), git(&top, &["ls-files", "-s"])), (head, index));

        // 再還原回來
        let before = list(&top, "s").unwrap().remove(1);
        let back = preview(&top, &scratch, &before).unwrap();
        apply(&top, &scratch, ("s", "x"), &back.current, &before).unwrap();
        assert_eq!((file("a.txt").as_deref(), file("新/new file.txt").as_deref()), (Some("four"), Some("new")));
        assert_eq!(file("gone.txt"), None);
    }

    /// 快照裡的檔案後來被忽略：會蓋掉使用者的東西，整個不做
    #[test]
    fn an_ignored_file_is_never_overwritten() {
        let root = tempfile::tempdir().unwrap();
        let (top, scratch) = (root.path().join("repo"), root.path().join("scratch"));
        fs::create_dir_all(&top).unwrap();
        git(&top, &["init", "-q"]);
        fs::write(top.join(".env"), "old").unwrap();
        fs::write(top.join("a.txt"), "old").unwrap();
        take(&top, &scratch, "s", "x").unwrap();
        fs::write(top.join(".gitignore"), ".env\n").unwrap();
        fs::write(top.join(".env"), "secret").unwrap();
        fs::write(top.join("a.txt"), "new").unwrap();
        let first = list(&top, "s").unwrap().remove(0);
        assert!(preview(&top, &scratch, &first).unwrap_err().to_string().starts_with(".env would be"));
        // 看過清單之後才冒出來的也一樣
        let current = working_tree(&top, &scratch).unwrap();
        assert!(apply(&top, &scratch, ("s", "y"), &current, &first).is_err());
        let read = |name: &str| fs::read_to_string(top.join(name)).unwrap();
        assert_eq!((read(".env"), read("a.txt")), ("secret".to_owned(), "new".to_owned()));
        // 上層的位置被一個檔案占著也算
        assert!(super::occupied(&top, ".env/inner") && !super::occupied(&top, "free/inner"));
    }
}
