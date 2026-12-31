//! 標籤。

use std::path::Path;

use am_core::problem::Outcome;

use crate::changes::{checked, run};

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

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use super::list;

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
}
