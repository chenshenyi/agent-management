//! 標籤。連網的命令只組出來，由呼叫的人限時執行。

use std::path::Path;
use std::process::Command;

use am_core::problem::{Outcome, Problem};
use am_core::trf;

use crate::changes::{branch, checked, run};
use crate::sync::{command, remote_of};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    /// 指到的 commit；附註標籤是它裡面的那一個
    pub commit: String,
    /// 建立的時間（Unix 秒）；一般標籤是 commit 的時間
    pub at: i64,
    /// 附註標籤的第一行；一般標籤是 commit 的標題
    pub subject: String,
}

/// 新的在前
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn list(top: &Path) -> Outcome<Vec<Tag>> {
    // `*objectname` 只有附註標籤才有
    let format =
        "--format=%(refname:strip=2)%1f%(objectname)%1f%(*objectname)%1f%(creatordate:unix)%1f%(contents:subject)";
    let output = run(top, &["for-each-ref", "--sort=-creatordate", format, "refs/tags"], &[], None)?;
    let one = |line: &str| {
        let mut fields = line.splitn(5, '\u{1f}');
        let (name, own, inner) = (fields.next()?, fields.next()?, fields.next()?);
        let (at, subject) = (fields.next()?, fields.next()?);
        let commit = if inner.is_empty() { own } else { inner };
        Some(Tag {
            name: name.to_owned(),
            commit: commit.to_owned(),
            at: at.parse().unwrap_or_default(),
            subject: subject.to_owned(),
        })
    };
    Ok(checked(&output, "git for-each-ref ")?.lines().filter_map(one).collect())
}

/// `name` 之前最近的標籤，與從它到 `name` 之間的 commit 標題，新的在前，不含合併的。
/// `name` 還沒建立就從目前的 commit 算；前面沒有標籤就是全部
///
/// # Errors
///
/// 還沒有 commit，或 git 失敗。
pub fn since_previous(top: &Path, name: &str) -> Outcome<(Option<String>, Vec<String>)> {
    let end = find(top, name).unwrap_or_else(|_missing| "HEAD".to_owned());
    // 標籤自己的 commit 不算；它的上一個 commit 沒有（第一個 commit）就是前面沒有標籤
    let from = if end == "HEAD" { end.clone() } else { format!("{end}^") };
    let previous = crate::git(top, &["describe", "--tags", "--abbrev=0", &from]).ok();
    let range = previous.as_ref().map_or_else(|| end.clone(), |one| format!("{}..{end}", full(one)));
    let output =
        run(top, &["log", "--no-merges", "--format=%s", "--max-count=200", "--end-of-options", &range], &[], None)?;
    Ok((previous, checked(&output, "git log ")?.lines().map(str::to_owned).collect()))
}

fn full(name: &str) -> String {
    format!("refs/tags/{name}")
}

/// 標籤與物件的 hash；沒有就說沒有
fn find(top: &Path, name: &str) -> Outcome<String> {
    // 用完整的名稱找：同名的分支不算
    crate::git(top, &["rev-parse", "--verify", "--quiet", "--end-of-options", &full(name)])
        .map_err(|_missing| Problem::Refused(trf!("There is no tag {name}", name)))
}

/// 在 `commit`（省略是目前的）上建一個；有 `message` 就是附註標籤。不蓋掉已經有的
///
/// # Errors
///
/// 名稱不合法或已經有了、沒有那個 commit，或 git 失敗。
pub fn create(top: &Path, name: &str, commit: Option<&str>, message: &str) -> Outcome {
    if !crate::valid_name(top, name) {
        return Err(Problem::Refused(trf!("“{name}” cannot be a tag name", name)));
    }
    if find(top, name).is_ok() {
        return Err(Problem::Refused(trf!("There is already a tag {name}", name)));
    }
    let at = commit.unwrap_or("HEAD");
    let at =
        crate::commit_of(top, at).ok_or_else(|| Problem::Refused(trf!("There is no commit {commit}", commit = at)))?;
    let message = message.trim();
    let written = format!("--message={message}");
    let mut arguments = vec!["tag"];
    arguments.extend((!message.is_empty()).then_some(["--annotate", written.as_str()]).into_iter().flatten());
    arguments.extend(["--", name, &at]);
    checked(&run(top, &arguments, &[], None)?, "git tag ").map(drop)
}

/// 只刪本機的；回傳它原本是哪個物件，還沒被 git 清掉之前找得回來
///
/// # Errors
///
/// 沒有這個標籤，或 git 失敗。
pub fn delete(top: &Path, name: &str) -> Outcome<String> {
    let was = find(top, name)?;
    checked(&run(top, &["tag", "--delete", "--", name], &[], None)?, "git tag ").map(|_said| was)
}

/// 推上 remote；那裡已經有同名而且不同的就失敗，不強推
///
/// # Errors
///
/// 沒有這個標籤、沒有 remote，或 git 執行不了。
pub fn push(top: &Path, name: &str) -> Outcome<Command> {
    find(top, name)?;
    let mut made = command(top);
    made.args(["push", "--", &remote_of(top, &branch(top))?, &format!("{0}:{0}", full(name))]);
    Ok(made)
}

/// 刪掉 remote 上的，本機的不動
///
/// # Errors
///
/// 名稱不合法、沒有 remote，或 git 執行不了。
pub fn delete_remote(top: &Path, name: &str) -> Outcome<Command> {
    if !crate::valid_name(top, name) {
        return Err(Problem::Refused(trf!("“{name}” cannot be a tag name", name)));
    }
    let mut made = command(top);
    made.args(["push", "--", &remote_of(top, &branch(top))?, &format!(":{}", full(name))]);
    Ok(made)
}

/// 問 remote 有哪些標籤；輸出給 [`remote_names`] 讀
///
/// # Errors
///
/// 沒有 remote，或 git 執行不了。
pub fn ask_remote(top: &Path) -> Outcome<Command> {
    let mut made = command(top);
    made.args(["ls-remote", "--tags", "--refs", "--", &remote_of(top, &branch(top))?]);
    Ok(made)
}

/// `ls-remote` 的輸出裡的標籤名稱
#[must_use]
pub fn remote_names(output: &str) -> Vec<String> {
    let name = |line: &str| line.split_once('\t')?.1.strip_prefix("refs/tags/").map(str::to_owned);
    output.lines().filter_map(name).collect()
}

/// 建立時的預設名稱：最新的標籤像版本號就把最後一個數字加一
#[must_use]
pub fn next(tags: &[Tag]) -> Option<String> {
    let last = &tags.first()?.name;
    let digits = last.chars().rev().take_while(char::is_ascii_digit).count();
    let (head, number) = last.split_at_checked(last.len().checked_sub(digits)?)?;
    let number: u64 = number.parse().ok()?;
    head.ends_with('.').then(|| format!("{head}{}", number.saturating_add(1)))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use super::{Tag, ask_remote, create, delete, delete_remote, list, next, push, remote_names};

    fn git(top: &Path, arguments: &[&str]) {
        let author = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "tag.gpgsign=false"];
        let done = Command::new("git").arg("-C").arg(top).args(author).args(arguments).output().unwrap();
        assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
    }

    #[test]
    fn an_annotated_tag_points_at_its_commit() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path();
        git(top, &["init", "--quiet"]);
        assert_eq!(list(top).unwrap(), []);
        git(top, &["-c", "commit.gpgsign=false", "commit", "--quiet", "--allow-empty", "--no-verify", "-m", "first"]);
        git(top, &["tag", "group/plain"]);
        git(top, &["tag", "-a", "v1", "-m", "說明"]);
        let head = crate::commit_of(top, "HEAD").unwrap();
        let mut found = list(top).unwrap();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        let shown: Vec<_> = found.iter().map(|one| (one.name.as_str(), one.subject.as_str())).collect();
        assert_eq!(shown, [("group/plain", "first"), ("v1", "說明")]);
        assert!(found.iter().all(|one| one.commit == head && one.at > 0));
    }

    #[test]
    fn a_tag_is_made_pushed_and_deleted_on_both_sides() {
        let root = tempfile::tempdir().unwrap();
        let (top, remote) = (root.path().join("work"), root.path().join("remote.git"));
        git(root.path(), &["init", "--quiet", "--bare", remote.to_str().unwrap()]);
        git(root.path(), &["init", "--quiet", top.to_str().unwrap()]);
        git(&top, &["-c", "commit.gpgsign=false", "commit", "--quiet", "--allow-empty", "--no-verify", "-m", "first"]);
        git(&top, &["branch", "v1.0.0"]);
        create(&top, "v1.0.0", None, "").unwrap();
        assert!(create(&top, "v1.0.0", None, "").is_err() && create(&top, "a b", None, "").is_err());
        assert!(create(&top, "-d", None, "").is_err() && create(&top, "x", Some("nope"), "").is_err());
        assert!(push(&top, "v1.0.0").is_err(), "no remote");
        git(&top, &["remote", "add", "origin", remote.to_str().unwrap()]);
        let there = || {
            let done = ask_remote(&top).unwrap().output().unwrap();
            remote_names(&String::from_utf8(done.stdout).unwrap())
        };
        assert!(push(&top, "v1.0.0").unwrap().output().unwrap().status.success());
        assert_eq!(there(), ["v1.0.0"]);
        assert_eq!(delete(&top, "v1.0.0").unwrap(), crate::commit_of(&top, "HEAD").unwrap());
        assert!(delete(&top, "v1.0.0").is_err() && push(&top, "v1.0.0").is_err());
        assert_eq!(there(), ["v1.0.0"], "deleting here leaves the remote alone");
        assert!(delete_remote(&top, "v1.0.0").unwrap().output().unwrap().status.success());
        assert_eq!(there(), Vec::<String>::new());
        assert!(crate::branch_exists(&top, "v1.0.0"), "a branch with the same name stays");
    }

    #[test]
    fn the_next_version_is_suggested() {
        let after =
            |name: &str| next(&[Tag { name: name.to_owned(), commit: String::new(), at: 0, subject: String::new() }]);
        assert_eq!(after("v1.2.9").as_deref(), Some("v1.2.10"));
        assert_eq!((after("release"), after("build-7"), after("v1."), next(&[])), (None, None, None, None));
    }
}
