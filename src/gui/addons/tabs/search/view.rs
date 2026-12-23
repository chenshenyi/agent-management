//! 搜尋分頁畫的東西：欄位與開關、結果的每一列，與結果上面的摘要。

use super::{Search, lock};
use am_core::locale::tr;
use am_explorer::results::{self, Row};
use am_explorer::search::Match;
use am_explorer::template;
use am_plugin::{Action, Field, Segment, TabRow};

fn match_row(search: &Search, path: &str, depth: usize, found: &Match, replacing: bool) -> TabRow {
    let key = format!("{path}:{}", found.line);
    let style = if replacing { "removed" } else { "match" };
    let mut segments = vec![
        Segment { text: found.before.clone(), style: "muted".to_owned() },
        Segment { text: found.found.clone(), style: style.to_owned() },
    ];
    if let Some(new) = found.replaced.as_ref().filter(|text| replacing && !text.is_empty()) {
        segments.push(Segment { text: new.clone(), style: "added".to_owned() });
    }
    segments.push(Segment { text: found.after.clone(), style: "muted".to_owned() });
    TabRow {
        id: format!("m:{key}"),
        text: format!("{} {}{}{}", found.line, found.before, found.found, found.after),
        depth: u32::try_from(depth).unwrap_or_default(),
        selected: search.selected == key,
        segments,
        ..TabRow::default()
    }
}

pub(super) fn rows(search: &Search) -> Vec<TabRow> {
    let files = lock(&search.run.files);
    let folders = if search.options.tree { results::folders(&files) } else { Vec::new() };
    let replacing = !search.options.replacement.is_empty();
    results::rows(&files, &folders, &search.collapsed)
        .into_iter()
        .map(|row| match row {
            Row::Folder { path, name, depth, open } => TabRow {
                id: format!("d:{path}"),
                text: name.to_owned(),
                depth: u32::try_from(depth).unwrap_or_default(),
                expanded: Some(open),
                selected: search.selected == path,
                strong: true,
                ..TabRow::default()
            },
            Row::File { path, name, depth, open, count } => TabRow {
                id: format!("f:{path}"),
                text: name.to_owned(),
                detail: count.to_string(),
                depth: u32::try_from(depth).unwrap_or_default(),
                expanded: Some(open),
                selected: search.selected == path,
                strong: true,
                buttons: if replacing {
                    vec![Action {
                        id: "replace-file".to_owned(),
                        title: tr("Replace in this file").to_owned(),
                        icon: "replace".to_owned(),
                        ..Action::default()
                    }]
                } else {
                    Vec::new()
                },
                ..TabRow::default()
            },
            Row::Match { path, depth, found } => match_row(search, path, depth, found, replacing),
        })
        .collect()
}

/// 搜尋的狀態；`$1` 在沒開 regex 時只是普通的字，先說一聲
pub(super) fn lines(search: &Search) -> Vec<String> {
    let status = lock(&search.run.status).clone();
    let literal = !search.options.regex && template::has_reference(&search.options.replacement);
    let hint = literal.then(|| {
        tr("$1 and $0 in the replacement are written as they are; turn on Regex to insert the matched text").to_owned()
    });
    Some(status).filter(|text| !text.is_empty()).into_iter().chain(hint).collect()
}

/// 取代與限定檔案的欄位要不要露出來；裡面填了東西時不能收，不然看不出結果為什麼變少
pub(super) fn toggles(search: &Search) -> Vec<Action> {
    let own = &search.options;
    vec![Action {
        disabled: own.filled(),
        ..button("advanced", tr("Replace, or limit which files"), "replace", own.expanded())
    }]
}

/// 有結果才給樹狀與平行的切換
pub(super) fn corner(search: &Search) -> Vec<Action> {
    if lock(&search.run.files).is_empty() {
        return Vec::new();
    }
    let (title, icon) = if search.options.tree { (tr("Show as list"), "list") } else { (tr("Show as tree"), "tree") };
    vec![button("tree", title, icon, false)]
}

pub(super) fn fields(search: &Search) -> Vec<Field> {
    let own = &search.options;
    let field = |id: &str, placeholder: &str, value: &str| Field {
        id: id.to_owned(),
        placeholder: placeholder.to_owned(),
        value: value.to_owned(),
        ..Field::default()
    };
    let nothing = lock(&search.run.files).is_empty();
    let replace = |id: &str, title: &str| Action { disabled: nothing, ..button(id, title, "", false) };
    let mut found = vec![Field {
        inner: vec![
            button("case", tr("Match case"), "case", own.case_sensitive),
            button("regex", "Regex", "regex", own.regex),
        ],
        ..field("query", tr("Search contents (Enter)"), &own.query)
    }];
    if own.expanded() {
        found.push(Field {
            buttons: vec![replace("replace-first", tr("Replace")), replace("replace-all", tr("All"))],
            ..field(
                "replacement",
                if own.regex { tr("Replace with ($1 works)") } else { tr("Replace with") },
                &own.replacement,
            )
        });
        found.push(field("include", tr("Only in: *.rs, src/**"), &own.include));
        found.push(field("exclude", tr("Exclude: docs/, *.lock"), &own.exclude));
    }
    found
}

fn button(id: &str, title: &str, icon: &str, checked: bool) -> Action {
    Action { id: id.to_owned(), title: title.to_owned(), icon: icon.to_owned(), checked, ..Action::default() }
}
