//! 把 unified diff 與檔案內容變成畫面上的行：解析、收合檔案、依寬度折行。

use am_core::locale::tr;
use std::collections::BTreeSet;
use std::mem;

/// 最多顯示的行數
pub const LINE_LIMIT: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Context,
    Added,
    Removed,
    /// `@@` 區段標頭與說明
    Note,
    /// 一個 commit 裡每個檔案的標頭，`text` 是檔案路徑；可以收合它底下的行
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub kind: Kind,
    pub text: String,
}

fn start(range: &str) -> usize {
    let number = range.trim_start_matches(['-', '+']).split(',').next().unwrap_or_default();
    number.parse().unwrap_or(1)
}

#[must_use]
pub fn note(text: &str) -> Line {
    Line { old: None, new: None, kind: Kind::Note, text: text.to_owned() }
}

/// 超過上限時最後一行說明被截掉
fn limited(mut lines: Vec<Line>) -> Vec<Line> {
    if lines.len() > LINE_LIMIT {
        lines.truncate(LINE_LIMIT);
        lines.push(note(tr("…too long, the rest is not shown")));
    }
    lines
}

#[must_use]
pub fn parse(diff: &str) -> Vec<Line> {
    parse_with(diff, false)
}

/// 一個 commit 改很多檔案時，每個檔案前面加一行檔名
#[must_use]
pub fn parse_files(diff: &str) -> Vec<Line> {
    parse_with(diff, true)
}

fn parse_with(diff: &str, headers: bool) -> Vec<Line> {
    let mut lines = Vec::new();
    let (mut old, mut new) = (0_usize, 0_usize);
    let mut inside = false;
    for raw in diff.lines().take(LINE_LIMIT.saturating_add(100)) {
        if raw.starts_with("@@") {
            let mut ranges = raw.split(' ').skip(1);
            old = ranges.next().map_or(1, start);
            new = ranges.next().map_or(1, start);
            inside = true;
            lines.push(note(raw));
            continue;
        }
        if raw.starts_with("diff --git") {
            inside = false;
            if headers {
                let name = raw.rsplit_once(" b/").map_or(raw, |(_, name)| name);
                lines.push(Line { old: None, new: None, kind: Kind::File, text: name.to_owned() });
            }
        }
        if !inside {
            if raw.starts_with("Binary files") {
                lines.push(note(tr("Binary file, not shown")));
            } else if raw.starts_with("rename ") || raw.starts_with("new file") || raw.starts_with("deleted file") {
                lines.push(note(raw));
            }
            continue;
        }
        let mut characters = raw.chars();
        let marker = characters.next();
        let text = characters.as_str().to_owned();
        match marker {
            Some('+') => {
                lines.push(Line { old: None, new: Some(new), kind: Kind::Added, text });
                new = new.saturating_add(1);
            }
            Some('-') => {
                lines.push(Line { old: Some(old), new: None, kind: Kind::Removed, text });
                old = old.saturating_add(1);
            }
            Some(' ') => {
                lines.push(Line { old: Some(old), new: Some(new), kind: Kind::Context, text });
                old = old.saturating_add(1);
                new = new.saturating_add(1);
            }
            _ => lines.push(note(raw)),
        }
    }
    limited(lines)
}

/// 收合中的檔案（`collapsed` 裡的路徑）只留標頭，底下的行不要
#[must_use]
pub fn visible<'lines>(lines: &'lines [Line], collapsed: &BTreeSet<String>) -> Vec<&'lines Line> {
    let mut skipping = false;
    lines
        .iter()
        .filter(|line| {
            if line.kind == Kind::File {
                skipping = collapsed.contains(&line.text);
                return true;
            }
            !skipping
        })
        .collect()
}

/// 顯示寬度，單位是十分之一欄：等寬字一欄，中日韓與全形字約 1.7 欄（Menlo 12 號的 7.3 px 對應 12 px 的方塊字）
fn columns_of(character: char) -> usize {
    let code = u32::from(character);
    let wide = matches!(code, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6);
    if wide { 17 } else { 10 }
}

/// 長的行照顯示寬度（`columns` 欄，中日韓字算 1.7 欄）折成好幾行；折出來的後續行沒有行號，其他照舊。標頭不折
pub fn wrap(lines: &[&Line], columns: usize) -> Vec<Line> {
    let mut wrapped = Vec::with_capacity(lines.len());
    for line in lines {
        let text = line.text.replace('\t', "    ");
        if line.kind == Kind::File || columns < 8 || text.chars().map(columns_of).sum::<usize>() <= columns * 10 {
            wrapped.push(Line { text, ..(*line).clone() });
            continue;
        }
        let mut first = true;
        let mut current = String::new();
        let mut width = 0;
        for character in text.chars() {
            let step = columns_of(character);
            if width + step > columns * 10 && !current.is_empty() {
                let piece = Line { text: mem::take(&mut current), ..(*line).clone() };
                wrapped.push(if first { piece } else { Line { old: None, new: None, ..piece } });
                first = false;
                width = 0;
            }
            current.push(character);
            width += step;
        }
        let piece = Line { text: current, ..(*line).clone() };
        wrapped.push(if first { piece } else { Line { old: None, new: None, ..piece } });
    }
    wrapped
}

/// 整個檔案的內容；二進位檔只說明
#[must_use]
pub fn contents(bytes: &[u8]) -> Vec<Line> {
    if bytes.iter().take(8192).any(|&byte| byte == 0) {
        return vec![note(tr("Binary file, not shown"))];
    }
    let text = String::from_utf8_lossy(bytes);
    let lines = text.lines().take(LINE_LIMIT.saturating_add(1)).enumerate().map(|(index, line)| Line {
        old: None,
        new: Some(index.saturating_add(1)),
        kind: Kind::Context,
        text: line.to_owned(),
    });
    limited(lines.collect())
}

#[cfg(test)]
mod tests {
    use super::{Kind, contents, parse};

    #[test]
    fn numbers_both_sides() {
        let diff = "diff --git a/x b/x\nindex 1..2\n--- a/x\n+++ b/x\n@@ -3,2 +3,2 @@ fn a\n same\n-old\n+new\n";
        let found: Vec<_> = parse(diff).into_iter().map(|line| (line.old, line.new, line.kind)).collect();
        assert_eq!(
            found,
            [
                (None, None, Kind::Note),
                (Some(3), Some(3), Kind::Context),
                (Some(4), None, Kind::Removed),
                (None, Some(4), Kind::Added),
            ]
        );
    }

    #[test]
    fn binary_content_is_not_shown() {
        assert!(contents(b"a\0b").first().unwrap().text.contains("Binary"));
    }

    #[test]
    fn collapsed_files_keep_only_their_header() {
        use super::{Kind, parse_files, visible};
        use std::collections::BTreeSet;
        let diff = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\n+y\ndiff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1 +1 @@\n-p\n+q\n";
        let lines = parse_files(diff);
        let collapsed = BTreeSet::from(["a".to_owned()]);
        let shown: Vec<_> =
            visible(&lines, &collapsed).into_iter().map(|line| (line.kind, line.text.as_str())).collect();
        assert_eq!(shown[0], (Kind::File, "a"));
        assert_eq!(shown[1], (Kind::File, "b"));
        assert_eq!(shown.len(), 5);
    }

    #[test]
    fn long_lines_wrap_by_display_width_and_continuations_have_no_numbers() {
        use super::{Kind, Line, wrap};
        let line = Line { old: Some(3), new: Some(3), kind: Kind::Context, text: "abcdefghijklmnopqrst".to_owned() };
        let wrapped = wrap(&[&line], 8);
        let texts: Vec<_> = wrapped.iter().map(|one| (one.new, one.text.as_str())).collect();
        assert_eq!(texts, [(Some(3), "abcdefgh"), (None, "ijklmnop"), (None, "qrst")]);
        // 中文一個字 1.7 欄：8 欄放 4 個字，5 個字折成兩行
        let wide = Line { old: None, new: Some(1), kind: Kind::Context, text: "你好世界嗎".to_owned() };
        assert_eq!(wrap(&[&wide], 8).len(), 2);
        assert_eq!(wrap(&[&wide], 9).len(), 1);
        // 太窄就不折
        assert_eq!(wrap(&[&line], 7).len(), 1);
    }
}
