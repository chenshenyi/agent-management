//! 待處理總覽的列：照種類分組、可以收合，上面一排只看一種的標籤。

use std::collections::BTreeSet;
use std::iter;
use std::path::Path;

use super::super::super::ui::{FilterOption, ListItem};
use crate::actions::session::attention::{Entry, Kind};
use crate::system::clock::clock;
use am_core::locale::tr;
use am_core::trf;

/// 組的先後，越急的越前面
const ORDER: [Kind; 10] = [
    Kind::Asking,
    Kind::SignIn,
    Kind::Planned,
    Kind::Denied,
    Kind::Approval,
    Kind::Requested,
    Kind::Todo,
    Kind::Suggested,
    Kind::Failed,
    Kind::Done,
];
/// 一行標籤放得下的寬度（邏輯像素，估的）：窄的照中間欄最窄時，寬的照內容最寬時
pub const NARROW: u32 = 390;
pub const WIDE: u32 = 690;

pub const fn icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Asking => "question",
        Kind::SignIn => "claude",
        Kind::Planned => "plan",
        Kind::Denied => "terminal",
        Kind::Approval => "approval",
        Kind::Todo => "todo",
        Kind::Requested => "request",
        Kind::Suggested => "review",
        Kind::Failed => "failed",
        Kind::Done => "done",
    }
}

pub const fn tone(kind: Kind) -> &'static str {
    match kind {
        Kind::Asking | Kind::SignIn | Kind::Denied | Kind::Failed => "urgent",
        Kind::Planned | Kind::Approval | Kind::Todo | Kind::Requested | Kind::Suggested | Kind::Done => "",
    }
}

fn of(entries: &[Entry], kind: Kind) -> impl Iterator<Item = &Entry> {
    entries.iter().filter(move |one| one.kind == kind)
}

/// 只看的那一種沒有東西了就回到全部
pub fn still_there<'a>(entries: &[Entry], filter: &'a str) -> &'a str {
    if entries.iter().any(|one| one.kind.name() == filter) { filter } else { "" }
}

/// 區塊標題與底下的項目排成一份；`place` 給出「在哪個資料夾」與完整路徑
pub fn rows(
    entries: &[Entry],
    folded: &BTreeSet<String>,
    filter: &str,
    place: impl Fn(&Path) -> (String, String),
) -> Vec<ListItem> {
    let mut rows = Vec::new();
    for kind in ORDER.into_iter().filter(|kind| filter.is_empty() || kind.name() == filter) {
        let count = of(entries, kind).count();
        if count == 0 {
            continue;
        }
        let open = !folded.contains(kind.name());
        rows.push(ListItem {
            kind: "section".into(),
            id: kind.name().into(),
            title: kind.label().into(),
            count: i32::try_from(count).unwrap_or(i32::MAX),
            open,
            ..ListItem::default()
        });
        rows.extend(of(entries, kind).filter(|_| open).map(|one| {
            let (detail, hint) = one.place().map_or_default(&place);
            ListItem {
                id: one.event.as_str().into(),
                icon: icon(kind).into(),
                title: one.title.as_str().into(),
                detail: detail.into(),
                hint: hint.into(),
                tone: tone(kind).into(),
                time: one.at.map_or_default(clock).into(),
                dim: one.seen,
                dismissible: one.dismissible() && !one.seen,
                ..ListItem::default()
            }
        }));
    }
    rows
}

/// 全部、與有東西的各種類，帶數量
pub fn tags(entries: &[Entry], filter: &str) -> Vec<FilterOption> {
    let option = |key: &str, label: &str, count: usize| FilterOption {
        key: key.into(),
        label: trf!("{label} {count}", label, count).into(),
        on: key == filter,
        ..FilterOption::default()
    };
    if entries.is_empty() {
        return Vec::new();
    }
    let kinds = ORDER.into_iter().filter_map(|kind| {
        let count = of(entries, kind).count();
        (count > 0).then(|| option(kind.name(), kind.label(), count))
    });
    iter::once(option("", tr("All"), entries.len())).chain(kinds).collect()
}

/// 一顆標籤大約多寬：中日文一個字約 12、其他約 7，加上左右留白與間隔
fn width(option: &FilterOption) -> u32 {
    let text: u32 = option.label.chars().map(|one| if one.is_ascii() { 7 } else { 12 }).sum();
    text.saturating_add(24)
}

/// 照寬度分行；一顆就超過的自己一行
pub fn lines(tags: Vec<FilterOption>, limit: u32) -> Vec<Vec<FilterOption>> {
    let mut lines: Vec<Vec<FilterOption>> = Vec::new();
    let mut used = 0_u32;
    for tag in tags {
        let wide = width(&tag);
        used = used.saturating_add(wide);
        match lines.last_mut() {
            Some(line) if used <= limit => line.push(tag),
            _ => {
                used = wide;
                lines.push(vec![tag]);
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use super::{lines, rows, still_there, tags};
    use crate::actions::session::attention::{Entry, Kind, Open};
    use crate::gui::ui::ListItem;

    fn entry(kind: Kind, title: &str) -> Entry {
        Entry {
            event: title.to_owned(),
            kind,
            id: title.to_owned(),
            title: title.to_owned(),
            directory: PathBuf::from("/w"),
            at: None,
            seen: kind == Kind::Failed,
            quiet: false,
            open: Open::Session,
        }
    }

    fn titles(found: &[ListItem]) -> Vec<String> {
        found.iter().map(|one| one.id.to_string()).collect()
    }

    #[test]
    fn groups_follow_urgency_and_can_be_folded_or_shown_alone() {
        let all =
            [entry(Kind::Todo, "t"), entry(Kind::Requested, "r"), entry(Kind::Asking, "a"), entry(Kind::Failed, "f")];
        let place = |_: &Path| (String::new(), String::new());
        let found = rows(&all, &BTreeSet::new(), "", place);
        assert_eq!(titles(&found), ["asking", "a", "review_requested", "r", "todo", "t", "failed", "f"]);
        assert!(found.last().unwrap().dim && !found.last().unwrap().dismissible);
        let folded = BTreeSet::from(["asking".to_owned()]);
        assert_eq!(titles(&rows(&all, &folded, "", place))[..3], ["asking", "review_requested", "r"]);
        assert_eq!(titles(&rows(&all, &folded, "todo", place)), ["todo", "t"]);
        // 只看的那一種處理完了
        assert_eq!((still_there(&all, "todo"), still_there(&all[1..], "todo")), ("todo", ""));
        let labels = tags(&all, "todo");
        assert_eq!(
            labels.iter().map(|one| one.key.as_str()).collect::<Vec<_>>(),
            ["", "asking", "review_requested", "todo", "failed"]
        );
        assert!(labels[3].on && !labels[0].on);
        assert_eq!(tags(&[], "").len(), 0);
        assert_eq!(lines(labels.clone(), 10).len(), labels.len());
        assert_eq!(lines(labels, 10_000).len(), 1);
    }
}
