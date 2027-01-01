//! 一份文字裡夾著別的語言：每一段用它自己的語言定義上色，再拼回同一行。

use std::ops::Range;

use crate::{Definition, Kind};

/// 語言定義，與它認得的副檔名
pub type Language<'a> = (&'a Definition, &'a str);

type Spans = Vec<(String, Kind)>;

/// 一行裡屬於第幾種語言的一段（字數）
type Piece = (Range<usize>, usize);

/// 每一行各有哪幾段；`parts` 是用換行接起來的位元組範圍
fn pieces(lines: &[&str], parts: &[(Range<usize>, usize)]) -> Vec<Vec<Piece>> {
    let mut parts = parts.iter().peekable();
    let mut start = 0_usize;
    let rows = lines.iter().map(|line| {
        let end = start.saturating_add(line.len());
        let characters = |byte: usize| {
            let byte = byte.clamp(start, end).saturating_sub(start);
            line.char_indices().take_while(|(at, _)| *at < byte).count()
        };
        let mut found = Vec::new();
        while let Some((range, language)) = parts.peek().filter(|(range, _)| range.start <= end) {
            let piece = characters(range.start)..characters(range.end);
            if !piece.is_empty() {
                found.push((piece, *language));
            }
            if range.end > end {
                // 接到下一行
                break;
            }
            parts.next();
        }
        start = end.saturating_add(1);
        found
    });
    rows.collect()
}

/// 只留 `keep` 說要的字，其他換成空白：行與欄的位置不變，別的語言的符號不會影響這一種
fn masked(lines: &[&str], rows: &[Vec<Piece>], keep: impl Fn(Option<usize>) -> bool) -> Vec<String> {
    let one = |(line, pieces): (&&str, &Vec<Piece>)| {
        let mut pieces = pieces.iter().peekable();
        let letters = line.chars().enumerate().map(|(at, letter)| {
            while pieces.next_if(|(range, _)| range.end <= at).is_some() {}
            let language = pieces.peek().filter(|(range, _)| range.contains(&at)).map(|(_, language)| *language);
            if keep(language) { letter } else { ' ' }
        });
        letters.collect()
    };
    lines.iter().zip(rows).map(one).collect()
}

/// 一行片段裡第幾個字到第幾個字
fn cut(spans: &[(String, Kind)], wanted: &Range<usize>) -> Spans {
    let mut at = 0_usize;
    let mut found = Spans::new();
    for (text, kind) in spans {
        let end = at.saturating_add(text.chars().count());
        let (from, to) = (wanted.start.max(at), wanted.end.min(end));
        if from < to {
            let text = text.chars().skip(from.saturating_sub(at)).take(to.saturating_sub(from)).collect();
            found.push((text, *kind));
        }
        at = end;
    }
    found
}

/// `base` 是整份的語言；`parts` 依序、不重疊，是 `lines` 用換行接起來的位元組範圍與 `languages` 的第幾個
#[must_use]
pub fn highlight(
    base: Language<'_>,
    lines: &[&str],
    languages: &[Language<'_>],
    parts: &[(Range<usize>, usize)],
) -> Vec<Spans> {
    if parts.is_empty() {
        return base.0.highlight(base.1, lines);
    }
    let rows = pieces(lines, parts);
    let color = |(definition, extension): Language<'_>, wanted: Option<usize>| {
        let text = masked(lines, &rows, |language| language == wanted);
        definition.highlight(extension, &text.iter().map(String::as_str).collect::<Vec<_>>())
    };
    let whole = color(base, None);
    let others: Vec<Vec<Spans>> =
        languages.iter().enumerate().map(|(index, &language)| color(language, Some(index))).collect();
    let join = |(row, (own, pieces)): (usize, (&Spans, &Vec<Piece>))| {
        let mut joined = Spans::new();
        let mut at = 0;
        for (range, language) in pieces {
            joined.extend(cut(own, &(at..range.start)));
            if let Some(spans) = others.get(*language).and_then(|all| all.get(row)) {
                joined.extend(cut(spans, range));
            }
            at = range.end;
        }
        joined.extend(cut(own, &(at..usize::MAX)));
        joined
    };
    whole.iter().zip(&rows).enumerate().map(join).collect()
}

#[cfg(test)]
mod tests {
    use super::highlight;
    use crate::{Definition, Kind};

    /// 夠分辨是哪個語言上的色：註解、字串、粗體
    fn definition(extension: &str) -> Definition {
        let rules = match extension {
            "md" => "[[rules]]\nkind = 'keyword'\npattern = '\\*\\*[^*]+\\*\\*'",
            _ => "[[rules]]\nkind = 'comment'\npattern = '#.*$'\n[[rules]]\nkind = 'string'\nstart = '\"'\nend = '\"'",
        };
        Definition::parse(&format!("extensions = [\"{extension}\"]\n{rules}")).unwrap()
    }

    #[test]
    fn each_part_is_colored_by_its_own_language() {
        let (markdown, yaml, html) = (definition("md"), definition("yaml"), definition("html"));
        let lines = ["---", "名: \"b\" # **c", "---", "**粗** <b class=\"x\">中</b> **尾**", ""];
        let source = lines.join("\n");
        let range = |part: &str| {
            let start = source.find(part).unwrap();
            start..start + part.len()
        };
        let parts = [(range("名: \"b\" # **c\n"), 0), (range("<b class=\"x\">"), 1), (range("</b>"), 1)];
        let found = highlight((&markdown, "md"), &lines, &[(&yaml, "yaml"), (&html, "html")], &parts);
        let whole: Vec<String> = found.iter().map(|row| row.iter().map(|(text, _)| text.as_str()).collect()).collect();
        assert_eq!(whole, lines);
        let kinds =
            |row: usize, text: &str| found[row].iter().find(|(one, _)| one.contains(text)).map(|(_, kind)| *kind);
        assert_eq!(kinds(1, "# **c"), Some(Kind::Comment));
        assert_eq!(kinds(1, "\"b\""), Some(Kind::Text));
        assert_eq!(kinds(3, "\"x\""), Some(Kind::Text));
        // front matter 裡沒收尾的粗體不影響內文
        let alone = markdown.highlight("md", &["**粗**"]);
        assert_eq!(kinds(3, "粗"), alone[0].iter().find(|(one, _)| one.contains('粗')).map(|(_, kind)| *kind));
        assert_eq!(kinds(3, "中"), Some(Kind::Plain));
    }
}
