//! 把一個 MR 抓下來看：head 與要合併進的分支記在 `refs/agent-management-mr/<MR>/`，不動分支、index 與工作目錄；
//! 再把整個 MR 的改動合成一個 commit，一般的 commit 檢視直接用。連網的命令只組出來，由呼叫的人限時執行。

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

use crate::changes::{checked, run};
use crate::remote::web_address;
use crate::snapshot::{IDENTITY, git};
use crate::{commit_of, sync};

const REF_ROOT: &str = "refs/agent-management-mr";

/// 一個 MR 的某一版
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Version {
    /// MR 分支最新的 commit
    pub head: String,
    /// 它從要合併進的分支分出來的地方
    pub start: String,
    /// 從 `start` 到 `head` 的改動合成的 commit；只在本機，不能拿去問網站
    pub commit: String,
}

/// 名稱換成一段合法的 ref：owner、repo 可以用 `.` 開頭、host 可以有埠號，直接放會被 git 拒絕
fn encoded(key: &str) -> String {
    let mut found = String::new();
    for letter in key.chars() {
        if letter.is_ascii_alphanumeric() || letter == '-' {
            found.push(letter);
        } else {
            found.extend([format!("_{:x}_", u32::from(letter))]);
        }
    }
    found
}

fn reference(key: &str, name: &str) -> String {
    format!("{REF_ROOT}/{}/{name}", encoded(key))
}

/// 從哪裡抓 `web`（`https://host/owner/repo`）：同一個 repo 的 remote（用它設好的登入方式），沒有就用網址
#[must_use]
pub fn source(top: &Path, web: &str) -> String {
    remote_of(top, web).unwrap_or_else(|| format!("{web}.git"))
}

/// 指到 `web`（`https://host/owner/repo`）的 remote 叫什麼；不只看 `origin`，從 fork clone 的通常是 `upstream`。
/// ssh 設定裡取的別名不是網域（沒有點），這時只比路徑
#[must_use]
pub fn remote_of(top: &Path, web: &str) -> Option<String> {
    let parts = |address: &str| {
        let rest = address.strip_prefix("https://")?;
        rest.split_once('/').map(|(host, path)| (host.to_lowercase(), path.to_lowercase()))
    };
    let wanted = parts(web);
    let names = git(top, &[], &["remote"]).unwrap_or_default();
    let known: Vec<(&str, (String, String))> = names
        .lines()
        .filter_map(|name| Some((name, parts(&web_address(&git(top, &[], &["remote", "get-url", name]).ok()?)?)?)))
        .collect();
    let exact = known.iter().find(|(_, place)| Some(place) == wanted.as_ref());
    let alias = || {
        known
            .iter()
            .find(|(_, (host, path))| !host.contains('.') && wanted.as_ref().is_some_and(|(_, one)| one == path))
    };
    exact.or_else(alias).map(|(name, _)| (*name).to_owned())
}

/// 抓一個東西（分支、`refs/pull/7/head` 或 commit）存成這個 MR 的 `name`
fn fetch(top: &Path, source: &str, key: &str, wanted: &str, name: &str) -> Command {
    let mut made = sync::command(top);
    made.args(["fetch", "--quiet", "--no-tags", "--no-write-fetch-head", "--no-recurse-submodules", "--", source]);
    made.arg(format!("+{wanted}:{}", reference(key, name)));
    made
}

/// 抓 MR 分支最新的那一版；`at` 是網站放它的地方（`refs/pull/7/head`），從 fork 開的也在那裡
#[must_use]
pub fn fetch_head(top: &Path, source: &str, key: &str, at: &str) -> Command {
    fetch(top, source, key, at, "head")
}

/// 抓要合併進的那一邊：分支名稱，或（分支已經刪掉、已經合併的）commit
#[must_use]
pub fn fetch_base(top: &Path, source: &str, key: &str, base: &str) -> Command {
    let whole = base.len() >= 40 && base.chars().all(|one| one.is_ascii_hexdigit());
    fetch(top, source, key, &if whole { base.to_owned() } else { format!("refs/heads/{base}") }, "base")
}

/// 用抓好的兩邊合成一個 commit：作者是開 MR 的人，訊息是標題與內文。時間固定成 head 的，同樣的內容永遠是同一個 hash
///
/// # Errors
///
/// 還沒抓、兩邊沒有共同的祖先，或 git 失敗。
pub fn compose(top: &Path, key: &str, author: &str, message: &str) -> Outcome<Version> {
    let missing = || Problem::Refused(tr("This MR has not been fetched here yet").to_owned());
    let head = commit_of(top, &reference(key, "head")).ok_or_else(missing)?;
    let base = commit_of(top, &reference(key, "base")).ok_or_else(missing)?;
    let start = git(top, &[], &["merge-base", &base, &head]).map_err(|_unrelated| {
        Problem::Refused(tr("This MR shares no history with the branch it merges into").to_owned())
    })?;
    let date = format!("{} +0000", git(top, &[], &["show", "--no-patch", "--format=@%ct", &head])?);
    let author = if author.trim().is_empty() { "?" } else { author };
    let mut environment: Vec<(&str, &OsStr)> =
        IDENTITY.iter().map(|(name, value)| (*name, OsStr::new(*value))).collect();
    environment.extend([
        ("GIT_AUTHOR_NAME", OsStr::new(author)),
        ("GIT_AUTHOR_DATE", OsStr::new(&date)),
        ("GIT_COMMITTER_DATE", OsStr::new(&date)),
    ]);
    let message = message.replace('\0', "");
    let commit = git(top, &environment, &["commit-tree", &format!("{head}^{{tree}}"), "-p", &start, "-m", &message])?;
    // 沒有 ref 指著的話，git 之後會把它清掉
    git(top, &[], &["update-ref", &reference(key, "view"), &commit])?;
    Ok(Version { head, start, commit })
}

/// 刪掉這個 MR 抓下來的；`top` 可以是同一個 repo 的任何一個 checkout
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn forget(top: &Path, key: &str) -> Outcome {
    let names = git(top, &[], &["for-each-ref", "--format=%(refname)", &format!("{REF_ROOT}/{}", encoded(key))])?;
    names.lines().try_for_each(|name| git(top, &[], &["update-ref", "-d", name]).map(drop))
}

/// 兩個 checkout 是不是同一個 repo（共用同一份 refs）
#[must_use]
pub fn shared(one: &Path, other: &Path) -> bool {
    let common = |top: &Path| git(top, &[], &["rev-parse", "--path-format=absolute", "--git-common-dir"]).ok();
    one == other || common(one).is_some_and(|found| common(other) == Some(found))
}

/// 一個 commit 動到的檔案 → 改完的內容的代號（刪掉的是一串 0）；內容一樣代號就一樣
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn blobs(top: &Path, commit: &str) -> Outcome<BTreeMap<String, String>> {
    let args = ["diff-tree", "-r", "--no-commit-id", "--no-renames", "--no-abbrev", "--raw", "-z", commit];
    let output = checked(&run(top, &args, &[], None)?, "git diff-tree ")?;
    let mut parts = output.split('\0');
    let mut found = BTreeMap::new();
    // `:舊模式 新模式 舊代號 新代號 狀態` NUL 路徑 NUL
    while let (Some(about), Some(path)) = (parts.next(), parts.next()) {
        if let Some(blob) = about.split(' ').nth(3) {
            found.insert(path.to_owned(), blob.to_owned());
        }
    }
    Ok(found)
}

/// `paths` 從 `start` 到 `head` 的 diff，跟網站上的一樣：前後三行、認改名、不照使用者的 diff 設定
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn patch(top: &Path, start: &str, head: &str, paths: &[String]) -> Outcome<String> {
    let args = [
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--unified=3",
        "--inter-hunk-context=0",
        "--diff-algorithm=myers",
        "--ignore-submodules=none",
        "--find-renames",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        start,
        head,
        "--",
    ];
    checked(&run(top, &args, paths, None)?, "git diff ")
}

/// `commit` 的檔案寫進 `scratch`（呼叫的人剛建好的空資料夾）底下，回傳寫到哪裡；不動工作目錄、index 與分支，也不建立 worktree。
/// 別人的 MR 可以放指到外面的 symlink，所以寫成一般的文字檔；LFS 的檔案只留指標，不連網
///
/// # Errors
///
/// 建不了資料夾，或 git 失敗。
pub fn export(top: &Path, commit: &str, scratch: &Path) -> Outcome<PathBuf> {
    let files = scratch.join("files");
    fs::create_dir_all(&files).map_err(|error| Problem::io(tr("create"), &files, &error))?;
    let index = scratch.join("index");
    let environment = [("GIT_INDEX_FILE", index.as_os_str()), ("GIT_LFS_SKIP_SMUDGE", OsStr::new("1"))];
    let prefix = format!("--prefix={}/", files.display());
    let done = git(top, &environment, &["read-tree", commit]).and_then(|_| {
        let args = ["-c", "core.symlinks=false", "checkout-index", "--all", "--ignore-skip-worktree-bits", &prefix];
        git(top, &environment, &args)
    });
    drop(fs::remove_file(&index));
    done.map(|_| files)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::process::Command;

    use super::{Version, blobs, compose, encoded, export, fetch_base, fetch_head, forget, source};

    fn git(directory: &Path, arguments: &[&str]) -> String {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
        let done = Command::new("git").arg("-C").arg(directory).args(who).args(arguments).output().unwrap();
        assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
        String::from_utf8_lossy(&done.stdout).trim().to_owned()
    }

    #[test]
    fn any_repository_name_becomes_a_valid_ref() {
        let root = tempfile::tempdir().unwrap();
        git(root.path(), &["init", "-q"]);
        for key in ["github.com/o/.github#7", "code.example:8443/o/r.lock#1", "h/o/a..b#2"] {
            git(root.path(), &["check-ref-format", &format!("refs/x/{}/head", encoded(key))]);
        }
        assert_ne!(encoded("a/b.c"), encoded("a/b/c"));
    }

    #[test]
    fn the_remote_of_the_same_repository_is_used() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path();
        git(top, &["init", "-q"]);
        for (name, address) in [
            ("origin", "git@github.com:me/r.git"),
            ("upstream", "https://github.com/Owner/R.git"),
            ("work", "git@work:team/r.git"),
        ] {
            git(top, &["remote", "add", name, address]);
        }
        for (web, expected) in [
            ("https://github.com/owner/r", "upstream"),
            ("https://github.com/me/r", "origin"),
            ("https://github.com/team/r", "work"),
            ("https://github.com/else/r", "https://github.com/else/r.git"),
            ("https://gitlab.com/me/r", "https://gitlab.com/me/r.git"),
        ] {
            assert_eq!(source(top, web), expected, "{web}");
        }
    }

    /// 寫出來的是那個 commit 的內容，symlink 不會指到外面；工作目錄與 index 不動
    #[test]
    fn the_files_of_a_commit_are_written_elsewhere() {
        let root = tempfile::tempdir().unwrap();
        let (top, scratch) = (root.path().join("repo"), root.path().join("scratch"));
        for folder in [top.join("in"), scratch.clone()] {
            fs::create_dir_all(folder).unwrap();
        }
        git(&top, &["init", "-q"]);
        fs::write(top.join("in/a"), "one\n").unwrap();
        symlink("/etc", top.join("out")).unwrap();
        git(&top, &["add", "."]);
        git(&top, &["commit", "-q", "-m", "one"]);
        fs::write(top.join("in/a"), "two\n").unwrap();
        fs::write(top.join("new"), "x").unwrap();
        git(&top, &["add", "new"]);
        let files = export(&top, "HEAD", &scratch).unwrap();
        assert_eq!(fs::read_to_string(files.join("in/a")).unwrap(), "one\n");
        assert!(fs::symlink_metadata(files.join("out")).unwrap().is_file() && !files.join("new").exists());
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 1);
        assert_eq!(git(&top, &["status", "--short"]), "M in/a\nA  new");
    }

    /// 只有 MR 自己的改動；主線後來多的不算。做兩次是同一個 commit，工作目錄與分支不動
    #[test]
    fn a_request_becomes_one_commit() {
        let root = tempfile::tempdir().unwrap();
        let there = root.path().join("there");
        fs::create_dir_all(&there).unwrap();
        git(&there, &["init", "-q", "-b", "main"]);
        let save = |name: &str, text: &str| {
            fs::write(there.join(name), text).unwrap();
            git(&there, &["add", "."]);
            git(&there, &["commit", "-q", "-m", name]);
        };
        save("a", "one\n");
        git(&there, &["checkout", "-q", "-b", "feat"]);
        save("b", "two\n");
        save("c", "three\n");
        git(&there, &["update-ref", "refs/pull/7/head", "feat"]);
        git(&there, &["checkout", "-q", "main"]);
        save("later", "x\n");
        let here = root.path().join("here");
        git(root.path(), &["init", "-q", "here"]);
        let (key, from) = ("github.com/o/r#7", there.to_str().unwrap());
        assert!(compose(&here, key, "mei", "t").is_err());
        for mut command in [fetch_head(&here, from, key, "refs/pull/7/head"), fetch_base(&here, from, key, "main")] {
            assert!(command.status().unwrap().success());
        }
        let made = compose(&here, key, "mei", "title\n\nbody").unwrap();
        assert_eq!(made, compose(&here, key, "mei", "title\n\nbody").unwrap());
        let Version { head, start, commit } = &made;
        assert_eq!((head, start), (&git(&there, &["rev-parse", "feat"]), &git(&there, &["rev-parse", "main~1"])));
        assert_eq!(blobs(&here, commit).unwrap().into_keys().collect::<Vec<_>>(), ["b", "c"]);
        assert_eq!(git(&here, &["show", "-s", "--format=%an %s", commit]), "mei title");
        assert_eq!(git(&here, &["for-each-ref", "refs/heads", "refs/remotes"]), "");
        forget(&here, key).unwrap();
        assert_eq!(git(&here, &["for-each-ref"]), "");
    }
}
