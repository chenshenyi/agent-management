//! 選單項目的整理與鍵盤移動。

use crate::gui::ui::MenuEntry;

/// 分隔線與一列的高度，跟 `ui/controls/popup/menu.slint` 一樣
const SEPARATOR: f32 = 9.0;
const ROW: f32 = 28.0;

/// 移除、刪除這類代號；代號裡 `:` 後面是對象
pub fn destructive(id: &str) -> bool {
    const WORDS: [&str; 9] =
        ["remove", "remove-session", "delete", "purge", "empty", "trash", "drop", "discard", "uninstall"];
    let word = id.split_once(':').map_or(id, |(word, _)| word);
    WORDS.contains(&word)
}

/// 危險的排到最後，跟其他的隔開
pub fn danger_last(entries: Vec<MenuEntry>) -> Vec<MenuEntry> {
    let (mut found, danger): (Vec<_>, Vec<_>) = entries.into_iter().partition(|one| !one.danger);
    if !danger.is_empty() {
        found.push(MenuEntry { separator: true, ..MenuEntry::default() });
        found.extend(danger);
    }
    found
}

/// `under` 這一層要列出的：藏起來的不算，開頭、結尾與連續的分隔線收掉
pub fn tidy(entries: &[MenuEntry], under: &str) -> Vec<MenuEntry> {
    let mut found: Vec<MenuEntry> = Vec::new();
    for one in entries.iter().filter(|one| !one.hidden && one.under == under) {
        if one.separator && found.last().is_none_or(|last| last.separator) {
            continue;
        }
        found.push(one.clone());
    }
    if found.last().is_some_and(|last| last.separator) {
        found.pop();
    }
    found
}

/// 圖示與勾選共用的那一欄要不要留
pub fn leading(entries: &[MenuEntry]) -> bool {
    entries.iter().any(|one| one.checkable || !one.icon.is_empty())
}

const fn usable(one: &MenuEntry) -> bool {
    !one.separator && !one.disabled
}

/// 往下（`up` 往上）下一個能按的，到底繞回去；還沒選時從頭（尾）開始
pub fn step(entries: &[MenuEntry], current: Option<usize>, up: bool) -> Option<usize> {
    let count = entries.len();
    let from = current.unwrap_or(if up { 0 } else { count.checked_sub(1)? });
    (1..=count)
        .map(|far| (from + if up { count - far } else { far }) % count)
        .find(|at| entries.get(*at).is_some_and(usable))
}

/// 從目前這一項的下一個找開頭是 `text` 的，不分大小寫
pub fn seek(entries: &[MenuEntry], current: Option<usize>, text: &str) -> Option<usize> {
    let wanted = text.trim().to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let count = entries.len();
    let from = current.map_or(0, |at| at + 1);
    (0..count)
        .map(|far| (from + far) % count)
        .find(|at| entries.get(*at).is_some_and(|one| usable(one) && one.title.to_lowercase().starts_with(&wanted)))
}

/// 第 `index` 項的上緣離清單上緣多遠
pub fn offset(entries: &[MenuEntry], index: usize) -> f32 {
    entries.iter().take(index).map(|one| if one.separator { SEPARATOR } else { ROW }).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(title: &str) -> MenuEntry {
        MenuEntry { id: title.into(), title: title.into(), ..MenuEntry::default() }
    }

    fn line() -> MenuEntry {
        MenuEntry { separator: true, ..MenuEntry::default() }
    }

    fn titles(entries: &[MenuEntry]) -> Vec<String> {
        entries.iter().map(|one| if one.separator { "-".into() } else { one.title.to_string() }).collect()
    }

    #[test]
    fn hidden_items_and_empty_groups_leave_no_extra_lines() {
        let hidden = |title: &str| MenuEntry { hidden: true, ..item(title) };
        let child = MenuEntry { under: "x".into(), ..item("child") };
        let entries = [line(), item("a"), line(), hidden("b"), line(), item("c"), child, line(), hidden("d")];
        assert_eq!(titles(&tidy(&entries, "")), ["a", "-", "c"]);
        assert_eq!(titles(&tidy(&entries, "x")), ["child"]);
        assert_eq!(tidy(&[line(), hidden("a"), line()], ""), []);
    }

    #[test]
    fn arrows_skip_lines_and_disabled_items_and_wrap() {
        let off = MenuEntry { disabled: true, ..item("off") };
        let entries = [item("a"), line(), off, item("b")];
        for (current, up, expected) in
            [(None, false, 0), (None, true, 3), (Some(0), false, 3), (Some(3), false, 0), (Some(0), true, 3)]
        {
            assert_eq!(step(&entries, current, up), Some(expected), "{current:?} {up}");
        }
        assert_eq!(step(&[], None, false), None);
        assert_eq!(step(&[line()], None, true), None);
    }

    #[test]
    fn typing_a_letter_goes_to_the_next_item_that_starts_with_it() {
        let entries = [item("Copy path"), item("New file…"), item("copy")];
        for (current, text, expected) in [
            (None, "c", Some(0)),
            (Some(0), "C", Some(2)),
            (Some(2), "c", Some(0)),
            (None, "x", None),
            (None, " ", None),
        ] {
            assert_eq!(seek(&entries, current, text), expected, "{current:?} {text}");
        }
    }

    #[test]
    fn destructive_items_are_named_and_moved_to_the_end() {
        for (id, expected) in [("trash", true), ("remove-session", true), ("remove:a", true), ("rename", false)] {
            assert_eq!(destructive(id), expected, "{id}");
        }
        let danger = |title: &str| MenuEntry { danger: true, ..item(title) };
        let found = danger_last(vec![danger("x"), item("a"), item("b")]);
        assert_eq!(titles(&found), ["a", "b", "-", "x"]);
        assert_eq!(titles(&danger_last(vec![item("a")])), ["a"]);
    }

    #[test]
    fn a_row_offset_counts_lines_as_thinner() {
        let entries = [item("a"), line(), item("b")];
        assert!((offset(&entries, 2) - 37.0).abs() < f32::EPSILON);
    }
}
