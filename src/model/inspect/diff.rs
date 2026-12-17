//! 把 unified diff 與檔案內容變成畫面上的行。

/// 最多顯示的行數
pub const LINE_LIMIT: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Context,
    Added,
    Removed,
    /// `@@` 區段標頭與說明
    Note,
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

pub fn note(text: &str) -> Line {
    Line { old: None, new: None, kind: Kind::Note, text: text.to_owned() }
}

/// 超過上限時最後一行說明被截掉
fn limited(mut lines: Vec<Line>) -> Vec<Line> {
    if lines.len() > LINE_LIMIT {
        lines.truncate(LINE_LIMIT);
        lines.push(note("…太長，後面不顯示"));
    }
    lines
}

pub fn parse(diff: &str) -> Vec<Line> {
    parse_with(diff, false)
}

/// 一個 commit 改很多檔案時，每個檔案前面加一行檔名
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
                lines.push(note(&format!("▸ {name}")));
            }
        }
        if !inside {
            if raw.starts_with("Binary files") {
                lines.push(note("二進位檔，不顯示內容"));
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

/// 整個檔案的內容；二進位檔只說明
pub fn contents(bytes: &[u8]) -> Vec<Line> {
    if bytes.iter().take(8192).any(|&byte| byte == 0) {
        return vec![note("二進位檔，不顯示內容")];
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
        assert!(contents(b"a\0b").first().unwrap().text.contains("二進位"));
    }
}
