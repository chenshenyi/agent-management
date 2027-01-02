//! 右側欄怎麼排：一個分頁是一疊功能，由上到下。這裡只有算排法，不碰畫面。

use serde::{Deserialize, Serialize};

/// 每個分頁由上到下有哪些功能
pub type Groups = Vec<Vec<String>>;

/// 內建的功能照預設的排法：同一組的疊在同一個分頁，名稱與圖示是第一個的
pub const USUAL: [&[&str]; 18] = [
    &["files"],
    &["search"],
    &["git", "compare", "branches", "stashes", "history"],
    &["mr"],
    &["issue"],
    &["pipeline"],
    &["milestone"],
    &["release"],
    &["tag"],
    &["inbox"],
    &["todo"],
    &["quick"],
    &["heavy"],
    &["cleanup"],
    &["memory"],
    &["approval"],
    &["snapshots"],
    &["devices"],
];

/// 跟別的疊在一起時預設收著、只露出標題的功能。連網的收著就不查，點開才查
const CLOSED: [&str; 10] =
    ["compare", "branches", "stashes", "mr", "issue", "pipeline", "milestone", "release", "tag", "inbox"];

/// 疊在一起時各佔多少高度：只看彼此的比例
const WEIGHTS: [(&str, u16); 5] =
    [("git", 4500), ("history", 3500), ("compare", 2000), ("branches", 2000), ("stashes", 2000)];
const WEIGHT: u16 = 4000;

/// 沒有自己一個 plugin 的功能是誰的
pub const fn owner(feature: &str) -> &str {
    match feature.as_bytes() {
        b"compare" | b"branches" | b"stashes" | b"history" => "git",
        _ => feature,
    }
}

pub fn open_by_default(feature: &str) -> bool {
    !CLOSED.contains(&feature)
}

pub fn usual_weight(feature: &str) -> u16 {
    WEIGHTS.iter().find(|(name, _)| *name == feature).map_or(WEIGHT, |(_, weight)| *weight)
}

/// 分頁移到哪一個的旁邊
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabSpot {
    Before(String),
    After(String),
}

/// 一個功能放到哪裡
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneSpot {
    /// 疊在這個功能的上面、下面（在它那個分頁）
    Above(String),
    Below(String),
    /// 疊到這個功能所在的分頁的最下面
    With(String),
    /// 自己一個分頁
    Alone,
}

/// 這個功能在第幾個分頁的第幾個
fn find(groups: &[Vec<String>], feature: &str) -> Option<(usize, usize)> {
    groups.iter().enumerate().find_map(|(tab, all)| Some((tab, all.iter().position(|one| one == feature)?)))
}

/// 全部功能的排法：存過的照存的。沒存過的內建功能疊到它預設的那一組，那一組都沒存過就自己一個分頁、
/// 接在預設的前一個後面；沒存過的外部分頁放最後
pub fn arranged(saved: &[Vec<String>], usual: &[&[&str]], external: &[String]) -> Groups {
    let mut groups = saved.to_vec();
    let mut next = 0;
    for set in usual {
        for (at, name) in set.iter().enumerate() {
            if let Some((tab, _)) = find(&groups, name) {
                if at == 0 {
                    next = tab.saturating_add(1);
                }
                continue;
            }
            let before = at.checked_sub(1).and_then(|index| find(&groups, set.get(index)?));
            if let Some((tab, row)) = before
                && let Some(stack) = groups.get_mut(tab)
            {
                stack.insert(row.saturating_add(1), (*name).to_owned());
            } else {
                groups.insert(next, vec![(*name).to_owned()]);
                next = next.saturating_add(1);
            }
        }
    }
    for name in external {
        if find(&groups, name).is_none() {
            groups.push(vec![name.clone()]);
        }
    }
    groups
}

/// 把 `name` 那個分頁整個移到另一個的旁邊；要靠著的不在（或就是自己）時不動
pub fn relocated(mut groups: Groups, name: &str, spot: &TabSpot) -> Groups {
    let (TabSpot::Before(other) | TabSpot::After(other)) = spot;
    let (Some((from, _)), Some((to, _))) = (find(&groups, name), find(&groups, other)) else {
        return groups;
    };
    if from != to {
        let moved = groups.remove(from);
        let at = find(&groups, other).map_or(0, |(tab, _)| tab);
        groups.insert(at.saturating_add(usize::from(matches!(spot, TabSpot::After(_)))), moved);
    }
    groups
}

/// 把幾個功能（照順序）放到 `spot`；要靠著的不在或就是其中一個時不動。空掉的分頁拿掉
pub fn stacked(mut groups: Groups, names: &[String], spot: &PaneSpot) -> Groups {
    let other = match spot {
        PaneSpot::Above(other) | PaneSpot::Below(other) | PaneSpot::With(other) => Some(other),
        PaneSpot::Alone => None,
    };
    let Some(first) = names.first().and_then(|name| find(&groups, name)) else {
        return groups;
    };
    let whole = groups.get(first.0).is_some_and(|stack| stack.len() == names.len());
    if other.map_or(whole, |other| names.contains(other) || find(&groups, other).is_none()) {
        return groups;
    }
    let moved = || names.iter().cloned();
    for stack in &mut groups {
        stack.retain(|one| !names.contains(one));
    }
    match (spot, other.and_then(|other| find(&groups, other))) {
        (PaneSpot::Above(_), Some((tab, row))) => insert(&mut groups, tab, row, moved()),
        (PaneSpot::Below(_), Some((tab, row))) => insert(&mut groups, tab, row.saturating_add(1), moved()),
        (PaneSpot::With(_), Some((tab, _))) => insert(&mut groups, tab, usize::MAX, moved()),
        _ => groups.insert(first.0.saturating_add(1), moved().collect()),
    }
    groups.retain(|stack| !stack.is_empty());
    groups
}

fn insert(groups: &mut Groups, tab: usize, row: usize, names: impl Iterator<Item = String>) {
    if let Some(stack) = groups.get_mut(tab) {
        let at = row.min(stack.len());
        stack.splice(at..at, names);
    }
}

#[cfg(test)]
mod tests {
    use super::{Groups, PaneSpot, TabSpot, USUAL, arranged, relocated, stacked};

    /// `a+b c`：兩個分頁，第一個疊著 a 與 b
    fn groups(text: &str) -> Groups {
        text.split_whitespace().map(|tab| tab.split('+').map(str::to_owned).collect()).collect()
    }

    fn names(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    fn written(groups: &Groups) -> String {
        groups.iter().map(|tab| tab.join("+")).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn features_without_a_saved_place_go_where_they_are_by_default() {
        for (saved, usual, external, expected) in [
            // 沒存過：照預設，外部的在後
            ("", "files git+history todo", "notes", "files git+history todo notes"),
            // 新的內建分頁跟著它預設的前一個走，第一個就在最前面
            ("todo git files", "files git devices todo", "", "todo git devices files"),
            ("todo git", "files git todo", "", "files todo git"),
            ("todo files", "files one two todo", "", "todo files one two"),
            // 一組裡新的那幾個疊到已經有位置的那一個底下，不管它跟誰在一起
            ("todo+git+tag files", "files git+branches+history todo tag", "", "todo+git+branches+history+tag files"),
            // 使用者拆開的不併回去
            ("history git files", "files git+branches+history", "", "history git+branches files"),
            // 外部的在最後；移除了的留著位置，裝回來就在原位
            ("todo files notes", "files todo", "alpha notes", "todo files notes alpha"),
            ("files+notes todo", "files todo", "", "files+notes todo"),
        ] {
            let usual = groups(usual);
            let usual: Vec<Vec<&str>> = usual.iter().map(|tab| tab.iter().map(String::as_str).collect()).collect();
            let usual: Vec<&[&str]> = usual.iter().map(Vec::as_slice).collect();
            assert_eq!(written(&arranged(&groups(saved), &usual, &names(external))), expected, "{saved}");
        }
        // 只有一層順序的舊檔
        let old = "approval files search git mr todo snapshots";
        let found = written(&arranged(&groups(old), &USUAL, &[]));
        assert!(found.starts_with("approval files search git+compare+branches+stashes+history mr"), "{found}");
    }

    #[test]
    fn a_whole_tab_moves_beside_another() {
        let now = "files git+history todo notes";
        for (name, spot, expected) in [
            ("todo", TabSpot::Before("files".to_owned()), "todo files git+history notes"),
            ("git", TabSpot::After("todo".to_owned()), "files todo git+history notes"),
            ("files", TabSpot::After("history".to_owned()), "git+history files todo notes"),
            ("git", TabSpot::Before("history".to_owned()), now),
            ("git", TabSpot::After("missing".to_owned()), now),
        ] {
            assert_eq!(written(&relocated(groups(now), name, &spot)), expected, "{name} {spot:?}");
        }
    }

    #[test]
    fn a_feature_goes_into_any_tab_or_becomes_its_own() {
        let now = "files git+branches+history todo";
        for (moved, spot, expected) in [
            ("todo", PaneSpot::Above("files".to_owned()), "todo+files git+branches+history"),
            ("files", PaneSpot::Below("branches".to_owned()), "git+branches+files+history todo"),
            ("files", PaneSpot::With("branches".to_owned()), "git+branches+history+files todo"),
            ("history", PaneSpot::Above("git".to_owned()), "files history+git+branches todo"),
            ("branches", PaneSpot::Alone, "files git+history branches todo"),
            // 整個分頁併進另一個，順序不變
            ("git branches history", PaneSpot::With("todo".to_owned()), "files todo+git+branches+history"),
            // 已經自己一個、疊到自己身上、沒有的：都不動
            ("files", PaneSpot::Alone, now),
            ("git branches history", PaneSpot::Alone, now),
            ("git", PaneSpot::Below("git".to_owned()), now),
            ("git", PaneSpot::With("missing".to_owned()), now),
            ("missing", PaneSpot::Alone, now),
        ] {
            assert_eq!(written(&stacked(groups(now), &names(moved), &spot)), expected, "{moved} {spot:?}");
        }
    }
}
