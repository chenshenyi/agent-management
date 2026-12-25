//! markdown 原文裡用別的語言寫的地方：開頭的 front matter 與 HTML。只指出在哪裡，不管怎麼上色。

use std::ops::Range;

use pulldown_cmark::{Event, Parser};

use crate::document::{front_matter, options};

/// 依序、不重疊的（位元組範圍, 語言名稱）。`top` 是 `source` 從檔案第一行開始，才可能有 front matter
#[must_use]
pub fn embedded(source: &str, top: bool) -> Vec<(Range<usize>, &'static str)> {
    let mut found = Vec::new();
    let mut from = 0;
    if let Some(front) = top.then(|| front_matter(source)).flatten() {
        from = source.len().saturating_sub(front.body.len());
        // 欄位在開頭那一行分隔線之後
        let start = source.find('\n').map_or(0, |at| at.saturating_add(1));
        found.push((start..start.saturating_add(front.fields.len()), front.language));
    }
    let body = source.get(from..).unwrap_or_default();
    for (event, range) in Parser::new_ext(body, options()).into_offset_iter() {
        if matches!(event, Event::Html(_) | Event::InlineHtml(_)) {
            found.push((range.start.saturating_add(from)..range.end.saturating_add(from), "html"));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::embedded;

    fn parts(source: &str, top: bool) -> Vec<(&str, &'static str)> {
        embedded(source, top).into_iter().map(|(range, language)| (source.get(range).unwrap(), language)).collect()
    }

    #[test]
    fn front_matter_and_html_are_located() {
        let yaml = "---\nname: 中 # c\n---\n# T\n\na <b>x</b> `<i>` 1 < 2\n\n> <p>\n> q\n\n```html\n<hr>\n```\n";
        let html = [("<b>", "html"), ("</b>", "html"), ("<p>\n", "html"), ("q\n", "html")];
        assert_eq!(parts(yaml, true), [&[("name: 中 # c\n", "yaml")], &html[..]].concat());
        assert_eq!(parts("+++\r\na = 1\r\n+++\r\n", true), [("a = 1\r\n", "toml")]);
        // 從檔案中間開始的一段：`---` 是分隔線；沒收尾的也不是
        assert_eq!(parts("---\na: 1\n---\n", false), []);
        assert_eq!(parts("+++\na = 1\n---\n", true), []);
    }
}
