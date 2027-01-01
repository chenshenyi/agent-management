//! 中間欄的頁共用的列：一則內文或留言、寫字的卡片、右邊資料的標題與名稱。

use am_core::locale::tr;
use am_core::time;
use am_forge::board::feedback::visible;
use am_plugin::{Action, Field, TabRow};

/// `2026-01-01T00:00:00Z` → 「3 天前」
pub(super) fn age(at: &str) -> String {
    at.parse::<jiff::Timestamp>().map_or_default(|at| time::ago(at.as_second()))
}

/// 一則留言：作者、多久前與內容
pub(super) fn note(id: String, author: &str, at: &str, body: &str) -> TabRow {
    TabRow { id, card: true, label: author.to_owned(), detail: age(at), body: visible(body), ..TabRow::default() }
}

/// 一個 issue 或 MR 的說明；`change` 是改它的按鈕
pub(super) fn description(id: &str, author: &str, body: &str, change: Option<Action>) -> TabRow {
    let shown = note(id.to_owned(), author, "", body);
    let words = if shown.body.is_empty() { tr("No description").to_owned() } else { shown.body };
    TabRow { body: words, aside: change.into_iter().collect(), ..shown }
}

/// 寫字的卡片：一個多行的框與底下的按鈕。`field` 的代號換了，框就換成 `text`
pub(super) fn writing(id: &str, (field, hint, text): (&str, &str, &str), buttons: Vec<Action>) -> TabRow {
    let field = Field { multiline: true, ..Field::text(field, hint, text) };
    TabRow { id: id.to_owned(), card: true, field: Some(field), buttons, ..TabRow::default() }
}

/// 右邊一種資料的標題，尾端是改它的鉛筆
pub(super) fn section(text: &str, edit: Action) -> TabRow {
    TabRow { text: text.to_owned(), strong: true, buttons: vec![edit.icon("note")], ..TabRow::default() }
}

/// 一個名稱一列；沒有就說沒有
pub(super) fn listed(names: &[String]) -> Vec<TabRow> {
    if names.is_empty() {
        return vec![TabRow::note(tr("None"))];
    }
    names.iter().map(|name| TabRow { text: name.clone(), depth: 1, ..TabRow::default() }).collect()
}
