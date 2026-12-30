//! 跟 git 共用同一個 repo（colocated）的 jj。只讀，而且不讓 jj 快照工作目錄或匯入 git 的變化。
//! jj 平常讓 git 停在 detached HEAD：分支名稱要問它的 bookmark（2026-12-30，jj 0.48 實測）。

use std::path::Path;

use am_core::paths;

use crate::changes;

/// 這個 checkout 是 jj 的工作目錄。它的 git linked worktree 沒有 `.jj`，照一般的 git 處理
#[must_use]
pub fn checkout(top: &Path) -> bool {
    top.join(".jj").is_dir()
}

/// git 改寫歷史或換分支會跟 jj 打架：jj 的工作目錄而且 HEAD 是 detached
#[must_use]
pub fn guarded(top: &Path) -> bool {
    checkout(top) && changes::branch(top).is_empty()
}

/// 目前的位置
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head {
    /// 工作目錄那個變更的 change id（短的）
    pub change: String,
    /// 離它最近的 bookmark
    pub bookmarks: Vec<String>,
}

/// 一行一個 commit：change id、是不是工作目錄、bookmark
const TEMPLATE: &str = r#"change_id.shortest(8) ++ "\t" ++ current_working_copy ++ "\t" ++ local_bookmarks.map(|b| b.name()).join("\t") ++ "\n""#;

/// 找不到 `jj` 或它失敗是 `None`
#[must_use]
pub fn read(top: &Path) -> Option<Head> {
    let mut command = paths::command("jj");
    command.arg("--repository").arg(top);
    command.args(["--ignore-working-copy", "--no-pager", "--color=never", "log", "--no-graph"]);
    command.args(["--revisions", "@ | heads(::@ & bookmarks())", "--template", TEMPLATE]);
    let output = command.output().ok().filter(|one| one.status.success())?;
    parse(&String::from_utf8_lossy(&output.stdout))
}

fn parse(output: &str) -> Option<Head> {
    let mut found = Head::default();
    for line in output.lines() {
        let mut fields = line.split('\t');
        let (change, current) = (fields.next()?, fields.next()?);
        if current == "true" {
            change.clone_into(&mut found.change);
        }
        found.bookmarks.extend(fields.filter(|one| !one.is_empty()).map(str::to_owned));
    }
    (!found.change.is_empty()).then_some(found)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Head, checkout, parse};

    #[test]
    fn the_working_copy_and_the_nearest_bookmarks_are_read() {
        let head = |change: &str, bookmarks: &[&str]| {
            let bookmarks = bookmarks.iter().map(|&one| one.to_owned()).collect();
            Some(Head { change: change.to_owned(), bookmarks })
        };
        let cases = [
            ("abc\ttrue\t\nxyz\tfalse\tfeat\tother\n", head("abc", &["feat", "other"])),
            ("abc\ttrue\tfeat\n", head("abc", &["feat"])),
            ("abc\ttrue\t\n", head("abc", &[])),
            ("", None),
        ];
        for (output, expected) in cases {
            assert_eq!(parse(output), expected, "{output:?}");
        }
    }

    #[test]
    fn only_a_jj_folder_makes_a_checkout() {
        let root = tempfile::tempdir().unwrap();
        assert!(!checkout(root.path()));
        fs::write(root.path().join(".jj"), "").unwrap();
        assert!(!checkout(root.path()));
        fs::remove_file(root.path().join(".jj")).unwrap();
        fs::create_dir_all(root.path().join(".jj")).unwrap();
        assert!(checkout(root.path()));
    }
}
