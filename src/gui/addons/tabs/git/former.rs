//! 以前 Git 是一個分頁裡固定的三區，收合與比例存在它自己的檔案；第一次打開新的排法時帶過來。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use am_core::file;
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Former {
    closed: BTreeSet<String>,
    opened: BTreeSet<String>,
    /// 改動區、分支區佔的百分比，0 是沒調過
    split: u8,
    lower_split: u8,
}

/// 使用者改過的：哪些展開、收合，與各佔多少高度
pub fn arrangement(state: &Path) -> (BTreeMap<String, bool>, BTreeMap<String, u16>) {
    let former: Former = file::load(&state.join(super::FILE)).unwrap_or_default();
    let mut open: BTreeMap<String, bool> = former.opened.into_iter().map(|name| (name, true)).collect();
    if former.closed.contains("history") {
        open.insert("history".to_owned(), false);
    }
    let mut weights = BTreeMap::new();
    if (1..=70).contains(&former.split) && (1..=70).contains(&former.lower_split) {
        let history = 100_u8.saturating_sub(former.split).saturating_sub(former.lower_split).max(1);
        for (name, percent) in [("git", former.split), ("branches", former.lower_split), ("history", history)] {
            weights.insert(name.to_owned(), u16::from(percent).saturating_mul(100));
        }
    }
    (open, weights)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::arrangement;

    #[test]
    fn the_three_areas_keep_what_the_user_set() {
        let root = tempfile::tempdir().unwrap();
        let (open, weights) = arrangement(root.path());
        assert!(open.is_empty() && weights.is_empty());
        let old = r#"{"tree":true,"closed":["history","staged"],"opened":["branches"],"split":50,"lower_split":20}"#;
        fs::write(root.path().join("git-tab.json"), old).unwrap();
        let (opened, shares) = arrangement(root.path());
        assert_eq!((opened.len(), opened.get("branches"), opened.get("history")), (2, Some(&true), Some(&false)));
        assert_eq!(
            (shares.get("git"), shares.get("branches"), shares.get("history")),
            (Some(&5000), Some(&2000), Some(&3000))
        );
    }
}
