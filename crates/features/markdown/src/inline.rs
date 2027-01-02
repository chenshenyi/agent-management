//! 行內寫法的改寫：行內程式碼換成有顏色的字（畫面元件畫的底色框偏矮），指到檔案的文字變成可以點的連結。

use std::ops::Range;

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

/// 連結的位址開頭；後面是 `file` 回傳的編號
pub const FILE_LINK: &str = "am-file:";

/// 一段路徑最多看幾個字、試幾種長度
const LONGEST: usize = 300;
const LENGTHS: usize = 24;

/// ASCII 標點全部加反斜線，原文才不會被當成 markdown 或 HTML
#[must_use]
pub fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for letter in text.chars() {
        if letter.is_ascii_punctuation() {
            escaped.push('\\');
        }
        escaped.push(letter);
    }
    escaped
}

/// `路徑:行`、`路徑#L行` 拆成路徑與行號（沒有是 0）
#[must_use]
pub fn location(text: &str) -> (&str, u32) {
    let split = text.split_once("#L").or_else(|| text.split_once(':'));
    let Some((path, rest)) = split else {
        return (text, 0);
    };
    // `:12:3`、`#L12-L20` 只看第一個數字
    let digits = rest.split(|letter: char| !letter.is_ascii_digit()).next().unwrap_or_default();
    digits.parse().map_or((text, 0), |line| (path, line))
}

fn part_of_path(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || "_-./~:#".contains(letter)
}

/// 一段文字裡看起來像路徑的部分（有 `/` 或 `.`）
fn paths(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut start = None;
    for (index, letter) in text.char_indices().chain([(text.len(), ' ')]) {
        if part_of_path(letter) {
            start.get_or_insert(index);
        } else if let Some(begin) = start.take() {
            let word = text.get(begin..index).unwrap_or_default().trim_end_matches(['.', ':', '-', '#']);
            if word.contains(['/', '.']) && !word.contains("//") {
                found.push(begin..begin.saturating_add(word.len()));
            }
        }
    }
    found
}

/// 絕對路徑裡可能有空格或其他文字：從這裡開始、可能是一整段路徑的各種長度，長的在前
fn whole(text: &str, begin: usize) -> Vec<Range<usize>> {
    let rest = text.get(begin..).unwrap_or_default();
    if !(rest.starts_with("~/") || rest.starts_with('/')) {
        return Vec::new();
    }
    let mut ends = Vec::new();
    let mut before = '/';
    for (at, letter) in rest.char_indices().take(LONGEST).chain([(rest.len(), ' ')]) {
        if ends.len() == LENGTHS {
            break;
        }
        // 空格、標點，或英文接到其他文字的地方，都可能是路徑的結尾
        if !part_of_path(letter) && (part_of_path(before) || before.is_alphanumeric() && !letter.is_alphanumeric()) {
            let word = rest.get(..at).unwrap_or_default().trim_end_matches(['.', ':', '-', '#', ' ']);
            ends.push(begin..begin.saturating_add(word.len()));
        }
        if matches!(letter, '\n' | '<' | '>' | '|' | '"' | '`') {
            break;
        }
        before = letter;
    }
    ends.dedup();
    ends.reverse();
    ends
}

/// 從 `text` 這一段開始的、直接寫出來的網址：到空白、引號或其他文字為止，句尾的標點不算。
/// 結尾照原文找：裡面的 `&`、`_` 會把它切成好幾段字
fn addresses(source: &str, text: Range<usize>) -> impl Iterator<Item = Range<usize>> + '_ {
    let starts = source.get(text.clone()).unwrap_or_default().match_indices("http");
    starts.filter_map(move |(at, _)| {
        let begin = text.start.saturating_add(at);
        let rest = source.get(begin..)?;
        let host = rest.strip_prefix("https://").or_else(|| rest.strip_prefix("http://"))?;
        let inside = |one: char| one.is_ascii_graphic() && !"<>\"`|\\".contains(one);
        let end = rest.find(|one: char| !inside(one)).unwrap_or(rest.len());
        let mut address = rest.get(..end)?;
        loop {
            let shorter = address.trim_end_matches(['.', ',', ':', ';', '!', '?', '\'', '*', '_', ']']);
            let open = shorter.matches('(').count() < shorter.matches(')').count();
            let next = if open { shorter.strip_suffix(')').unwrap_or(shorter) } else { shorter };
            if next == address {
                break;
            }
            address = next;
        }
        let named = host.starts_with(|one: char| one.is_ascii_alphanumeric() || one == '[');
        (named && address.len() > rest.len().saturating_sub(host.len()))
            .then(|| begin..begin.saturating_add(address.len()))
    })
}

fn colored(text: &str, color: &str) -> String {
    format!("<font color=\"{color}\">{}</font>", escape(text))
}

fn link(label: &str, index: usize) -> String {
    format!("[{label}]({FILE_LINK}{index})")
}

/// 一段字（`range`）裡直接寫出來的網址與檔案位置
fn bare(
    source: &str,
    range: Range<usize>,
    file: &mut impl FnMut(&str) -> Option<usize>,
    changes: &mut Vec<(Range<usize>, String)>,
) {
    for found in addresses(source, range.clone()) {
        let address = source.get(found.clone()).unwrap_or_default();
        let shown = format!("[{}](<{address}>)", escape(address));
        changes.push((found, shown));
    }
    let text = source.get(range.clone()).unwrap_or_default();
    let mut done = 0;
    for near in paths(text) {
        if near.start < done {
            continue;
        }
        let mut lengths = whole(text, near.start).into_iter().chain([near]);
        let known = lengths.find_map(|one| Some((file(text.get(one.clone())?)?, one)));
        if let Some((index, found)) = known {
            done = found.end;
            let word = text.get(found.clone()).unwrap_or_default();
            let start = range.start.saturating_add(found.start);
            let end = range.start.saturating_add(found.end);
            changes.push((start..end, link(&escape(word), index)));
        }
    }
}

/// `file` 收到可能是檔案位置的字（`路徑`、`路徑:行`），指得到檔案就回傳它的編號
#[must_use]
pub fn decorate(source: &str, code_color: &str, mut file: impl FnMut(&str) -> Option<usize>) -> String {
    let mut changes: Vec<(Range<usize>, String)> = Vec::new();
    // 目前這個連結：原文範圍、目的地、裡面的字
    let mut inside: Option<(Range<usize>, String, String)> = None;
    for (event, range) in Parser::new(source).into_offset_iter() {
        if let Event::Start(Tag::Link { dest_url, .. }) = &event {
            inside = Some((range, dest_url.to_string(), String::new()));
        } else if matches!(event, Event::End(TagEnd::Link)) {
            let Some((whole, destination, label)) = inside.take() else {
                continue;
            };
            if destination.starts_with('#') {
                // 指到同一份裡的標題：畫面跳不過去，不畫成點了沒反應的連結
                changes.push((whole, escape(&label)));
            } else if (!destination.contains("://") || destination.starts_with("file://"))
                && let Some(index) = file(&destination)
            {
                changes.push((whole, link(&escape(&label), index)));
            }
        } else if let Event::Code(text) = &event {
            if let Some((_, _, label)) = &mut inside {
                label.push_str(text);
                changes.push((range, colored(text, code_color)));
                continue;
            }
            let shown = colored(text, code_color);
            changes.push((range, file(text).map_or_else(|| shown.clone(), |index| link(&shown, index))));
        } else if let Event::Text(text) = &event {
            if let Some((_, _, label)) = &mut inside {
                label.push_str(text);
            } else if source.get(range.clone()) == Some(text.as_ref()) {
                bare(source, range, &mut file, &mut changes);
            }
        }
    }
    // 整個連結換掉時，裡面的改動就不用了
    changes.sort_by_key(|(range, _)| (range.start, usize::MAX.saturating_sub(range.end)));
    let mut result = String::with_capacity(source.len());
    let mut copied = 0;
    for (range, replacement) in changes {
        if range.start < copied {
            continue;
        }
        result.push_str(source.get(copied..range.start).unwrap_or_default());
        result.push_str(&replacement);
        copied = range.end;
    }
    result.push_str(source.get(copied..).unwrap_or_default());
    result
}

#[cfg(test)]
mod tests {
    use super::{decorate, location};

    fn known(name: &str) -> Option<usize> {
        ["src/a.rs", "src/a.rs:12", "my_file.txt"].iter().position(|one| *one == name)
    }

    #[test]
    fn locations_split_into_path_and_line() {
        assert_eq!(location("src/a.rs:12"), ("src/a.rs", 12));
        assert_eq!(location("a.rs#L3-L9"), ("a.rs", 3));
        assert_eq!(location("a.rs:12:4"), ("a.rs", 12));
        assert_eq!(location("std::fs"), ("std::fs", 0));
    }

    #[test]
    fn an_absolute_path_is_taken_whole_even_with_spaces() {
        let places = ["/a b/c d.txt", "/a b/c d.txt:12", "~/我的 文件/x.md", "/a b"];
        let shown = |source| decorate(source, "#111111", |name| places.iter().position(|one| *one == name));
        assert_eq!(shown("see /a b/c d.txt and go"), "see [\\/a b\\/c d\\.txt](am-file:0) and go");
        assert_eq!(shown("在 /a b/c d.txt:12。"), "在 [\\/a b\\/c d\\.txt\\:12](am-file:1)。");
        assert_eq!(shown("看~/我的 文件/x.md，"), "看[\\~\\/我的 文件\\/x\\.md](am-file:2)，");
        assert_eq!(shown("in /a b."), "in [\\/a b](am-file:3).");
        assert_eq!(shown("[x](file:///a%20b)"), "[x](file:///a%20b)");
        assert_eq!(shown("他/她 and /usage"), "他/她 and /usage");
    }

    /// 連字號與斜線很多的路徑也要整段都是連結
    #[test]
    fn a_path_with_many_dashes_is_not_cut_short() {
        let long = format!("/{}/x.txt", "a-b-c".repeat(20));
        let shown =
            decorate(&format!("看 {long} 吧"), "#111111", |name| (name == long || name == "/a-b").then_some(0));
        assert!(shown.ends_with("x\\.txt](am-file:0) 吧"), "{shown}");
    }

    #[test]
    fn a_bare_address_becomes_a_link_without_the_text_around_it() {
        let shown = |source| decorate(source, "#111111", known);
        for (source, address, after) in [
            ("見 https://e.com/a_b?x=1&y=2。然後", "https://e.com/a_b?x=1&y=2", "。然後"),
            ("(see https://e.com/w_(a)).", "https://e.com/w_(a)", ")."),
            ("**https://e.com/src/a.rs**", "https://e.com/src/a.rs", "**"),
            ("http://localhost:3000, ok", "http://localhost:3000", ", ok"),
        ] {
            let result = shown(source);
            assert!(result.contains(&format!("](<{address}>){after}")), "{result}");
        }
        for plain in ["https://", "http 404", "`https://e.com`"] {
            assert!(!shown(plain).contains("](<"), "{plain}");
        }
    }

    #[test]
    fn files_become_links_and_code_gets_a_color() {
        let shown = |source| decorate(source, "#111111", known);
        assert_eq!(shown("看 src/a.rs:12。"), "看 [src\\/a\\.rs\\:12](am-file:1)。");
        assert_eq!(shown("`src/a.rs`"), "[<font color=\"#111111\">src\\/a\\.rs</font>](am-file:0)");
        assert_eq!(shown("`ls <x>`"), "<font color=\"#111111\">ls \\<x\\></font>");
        assert_eq!(shown("[這裡](src/a.rs)"), "[這裡](am-file:0)");
        assert_eq!(shown("my_file.txt."), "[my\\_file\\.txt](am-file:2)。".replace('。', "."));
        for untouched in ["[網站](https://example.com/src/a.rs)", "<https://example.com/x.rs>", "沒有 other.rs"] {
            assert_eq!(shown(untouched), untouched);
        }
    }
}
