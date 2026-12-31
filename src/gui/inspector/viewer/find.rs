//! 在正在改的檔案或 log 裡找字。全小寫的字不分大小寫，有大寫字母就照原樣找。

use std::ops::Range;

use super::super::super::Gui;
use super::edit::with_editor;
use am_core::locale::tr;
use am_core::trf;

/// 每一處的範圍（位元組）
pub(super) fn matches(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let any_case = !query.chars().any(char::is_uppercase);
    // 只換 ASCII 字母，位置不變
    let folded = if any_case { text.to_ascii_lowercase() } else { text.to_owned() };
    folded.match_indices(query).map(|(start, found)| start..start.saturating_add(found.len())).collect()
}

/// 往哪裡找
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seek {
    /// 要找的字改了：從現在標著的那一處開始
    Here,
    Next,
    Previous,
}

/// 第幾處；到底了從另一頭繼續。`marked` 是上次選起來的那一處，游標還在它後面才算數
fn choose(all: &[Range<usize>], cursor: usize, marked: Option<&Range<usize>>, seek: Seek) -> Option<usize> {
    let last = all.len().checked_sub(1)?;
    let start = marked.filter(|one| one.end == cursor).map_or(cursor, |one| one.start);
    Some(match seek {
        Seek::Here => all.iter().position(|one| one.start >= start).unwrap_or(0),
        Seek::Next => all.iter().position(|one| one.start >= cursor).unwrap_or(0),
        Seek::Previous => all.iter().rposition(|one| one.end <= start).unwrap_or(last),
    })
}

/// 找到的那一處選起來，寫出是第幾個
pub fn seek(gui: &Gui, seek: Seek) {
    with_editor(gui, |editor| {
        let query = editor.get_query();
        let all = matches(&editor.get_text(), &query);
        let cursor = usize::try_from(editor.get_cursor()).unwrap_or(0);
        let marked = gui.inspector.borrow().edits.marked.clone();
        let chosen = choose(&all, cursor, marked.as_ref(), seek);
        let place = chosen.and_then(|index| all.get(index).map(|one| (index, one.clone())));
        editor.set_found(match &place {
            Some((index, _)) => trf!("{index} of {total}", index = index.saturating_add(1), total = all.len()).into(),
            None if query.is_empty() => "".into(),
            None => tr("No matches").into(),
        });
        if let Some((_, range)) = &place {
            let byte = |at: usize| i32::try_from(at).unwrap_or(i32::MAX);
            editor.set_mark_start(byte(range.start));
            editor.set_mark_end(byte(range.end));
            editor.set_marks(editor.get_marks().wrapping_add(1));
        }
        gui.inspector.borrow_mut().edits.marked = place.map(|(_, range)| range);
    });
}

/// 字改了：只更新共幾個，不動游標
pub fn recount(gui: &Gui) {
    with_editor(gui, |editor| {
        let query = editor.get_query();
        if editor.get_finding() && !query.is_empty() {
            let total = matches(&editor.get_text(), &query).len();
            editor.set_found(if total == 0 { tr("No matches").into() } else { trf!("{total} found", total).into() });
        }
    });
}

/// 打開尋找欄；給了 `text` 就找它，跟現在找的一樣就跳到下一處
pub fn open(gui: &Gui, text: Option<&str>) {
    with_editor(gui, |editor| {
        editor.set_finding(true);
        editor.set_asked(editor.get_asked().wrapping_add(1));
        let again = text.is_some_and(|one| editor.get_query() == one);
        if let Some(text) = text {
            editor.set_query(text.into());
        }
        seek(gui, if again { Seek::Next } else { Seek::Here });
    });
}

pub fn close(gui: &Gui) {
    with_editor(gui, |editor| editor.set_finding(false));
    gui.inspector.borrow_mut().edits.marked = None;
}

#[cfg(test)]
mod tests {
    use super::{Seek, choose, matches};

    #[test]
    fn finding_goes_round_and_minds_capitals_only_when_typed() {
        let text = "One 一 one\nONE";
        let all = matches(text, "one");
        assert_eq!(all, [0..3, 8..11, 12..15]);
        let first = |query: &str| matches(text, query).first().cloned();
        assert_eq!((first("ONE"), first(""), first("一")), (Some(12..15), None, Some(4..7)));

        let at = |cursor, marked: Option<usize>, seek| choose(&all, cursor, marked.and_then(|one| all.get(one)), seek);
        assert_eq!(at(0, None, Seek::Here), Some(0));
        assert_eq!(at(3, Some(0), Seek::Here), Some(0), "多打一個字還停在同一處");
        assert_eq!(at(3, Some(0), Seek::Next), Some(1));
        assert_eq!(at(15, Some(2), Seek::Next), Some(0));
        assert_eq!(at(3, Some(0), Seek::Previous), Some(2));
        assert_eq!(at(11, Some(1), Seek::Previous), Some(0));
        assert_eq!(choose(&[], 0, None, Seek::Next), None);
    }
}
