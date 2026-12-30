//! 一個分支從分岔點之後改了什麼（`<父分支>...HEAD`），與合併會不會衝突。只看已 commit 的，不動工作目錄與 index。

use std::collections::BTreeMap;
use std::path::Path;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

use crate::changes::{checked, run};
use crate::{git, snapshot};

/// 一個檔案的增減行數；二進位檔是 `None`
pub type Counts = BTreeMap<String, Option<(u32, u32)>>;

/// 把 `base...head` 的改動寫成一個沒有 ref 指著的 commit（父節點是分岔點、內容是 `head`），
/// 讓一般的 commit 檢視直接用。同樣的兩端與訊息永遠是同一個 hash
///
/// # Errors
///
/// 兩邊沒有共同的起點（`Refused`），或 git 失敗。
pub fn change(top: &Path, base: &str, head: &str, message: &str) -> Outcome<String> {
    let fork = git(top, &["merge-base", base, head])
        .map_err(|_no_base| Problem::Refused(tr("The two branches have no commit in common").to_owned()))?;
    let seconds = git(top, &["show", "--no-show-signature", "--no-patch", "--format=%ct", head])?;
    let seconds = seconds.parse().unwrap_or_default();
    snapshot::synthesize(top, &fork, &format!("{head}^{{tree}}"), seconds, message)
}

/// `--numstat -z` 的輸出。改名的那一筆路徑是空的，後面跟著舊名與新名
fn parse_counts(output: &str) -> Counts {
    let mut found = Counts::new();
    let mut fields = output.split('\0');
    while let Some(record) = fields.next() {
        let mut parts = record.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let path = if path.is_empty() { fields.nth(1).unwrap_or_default() } else { path };
        found.insert(path.to_owned(), added.parse().ok().zip(removed.parse().ok()));
    }
    found
}

/// `commit` 跟它的父節點差幾行
///
/// # Errors
///
/// git 執行不了或回報失敗。
pub fn counts(top: &Path, commit: &str) -> Outcome<Counts> {
    let parent = format!("{commit}^");
    let args = ["diff", "--numstat", "-z", "-M", "--no-ext-diff", &parent, commit, "--"];
    Ok(parse_counts(&checked(&run(top, &args, &[], None)?, "git diff ")?))
}

#[cfg(test)]
mod tests {
    use super::parse_counts;

    #[test]
    fn reads_line_counts_with_renames_and_binary_files() {
        let found = parse_counts("2\t1\ta b.rs\0-\t-\timage.png\x000\t0\t\0old\0new\0");
        let listed: Vec<_> = found.iter().map(|(path, counts)| (path.as_str(), *counts)).collect();
        assert_eq!(listed, [("a b.rs", Some((2, 1))), ("image.png", None), ("new", Some((0, 0)))]);
    }
}
