//! 搜尋分頁畫的東西：欄位與開關、結果的每一列，與結果上面的摘要。

use super::{Search, lock};
use crate::gui::addons::tabs::tree::{file, folder};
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
        refer: format!("line:{key}"),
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
    let replacing = !search.options.replacement.is_empty();
    let tree = search.options.tree;
    results::rows(&files, tree, &search.collapsed)
        .into_iter()
        .map(|row| match row {
            Row::Folder { path, name, depth, open } => folder(
                TabRow {
                    refer: format!("folder:{path}"),
                    id: format!("d:{path}"),
                    depth: u32::try_from(depth).unwrap_or_default(),
                    selected: search.selected == path,
                    ..TabRow::default()
                },
                name,
                open,
            ),
            Row::File { path, name, depth, open, count } => {
                let base = TabRow {
                    refer: format!("file:{path}"),
                    id: format!("f:{path}"),
                    detail: count.to_string(),
                    depth: u32::try_from(depth).unwrap_or_default(),
                    expanded: Some(open),
                    selected: search.selected == path,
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
                };
                // 檔案列自己有箭頭，不用空出那一格
                TabRow { leaf: false, ..file(base, path, tree.then_some(name.as_str())) }
            }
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
        ..Action::new("advanced", tr("Replace, or limit which files")).icon("replace").checked(own.expanded())
    }]
}

/// 有結果才給樹狀與平行的切換
pub(super) fn corner(search: &Search) -> Vec<Action> {
    if lock(&search.run.files).is_empty() {
        return Vec::new();
    }
    let (title, icon) = if search.options.tree { (tr("Show as list"), "list") } else { (tr("Show as tree"), "tree") };
    vec![Action::new("tree", title).icon(icon)]
}

pub(super) fn fields(search: &Search) -> Vec<Field> {
    let own = &search.options;
    let nothing = lock(&search.run.files).is_empty();
    let replace = |id: &str, title: &str| Action::new(id, title).disabled(nothing);
    let mut found = vec![Field {
        inner: vec![
            Action::new("case", tr("Match case")).icon("case").checked(own.case_sensitive),
            Action::new("regex", "Regex").icon("regex").checked(own.regex),
        ],
        ..Field::text("query", tr("Search contents (Enter)"), &own.query)
    }];
    if own.expanded() {
        found.push(Field {
            buttons: vec![replace("replace-first", tr("Replace")), replace("replace-all", tr("All"))],
            ..Field::text(
                "replacement",
                if own.regex { tr("Replace with ($1 works)") } else { tr("Replace with") },
                &own.replacement,
            )
        });
        found.push(Field::text("include", tr("Only in: *.rs, src/**"), &own.include));
        found.push(Field::text("exclude", tr("Exclude: docs/, *.lock"), &own.exclude));
    }
    found
}
