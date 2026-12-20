//! 把檔案檢視裡反白的文字寫成要送給 agent 的引用。

/// 一行裡從 `anchor` 到 `cursor`（位元組位置，哪個在前都可以）的文字
#[must_use]
pub fn selected(line: &str, anchor: usize, cursor: usize) -> Option<&str> {
    line.get(anchor.min(cursor)..anchor.max(cursor)).filter(|text| !text.trim().is_empty())
}

/// `` `路徑:行號` `` 加一段引用；沒有行號（例如 diff 的說明行）就只寫路徑
#[must_use]
pub fn format(path: &str, line: Option<&str>, text: &str) -> String {
    let place = line.map_or_else(|| path.to_owned(), |number| format!("{path}:{number}"));
    format!("`{place}`\n> {text}\n")
}

/// 接在輸入框原本的文字後面：前面有字就先換行
#[must_use]
pub fn append(draft: &str, added: &str) -> String {
    if draft.is_empty() || draft.ends_with('\n') { format!("{draft}{added}") } else { format!("{draft}\n{added}") }
}

#[cfg(test)]
mod tests {
    use super::{append, format, selected};

    #[test]
    fn selection_offsets_work_in_either_direction_and_on_char_boundaries() {
        assert_eq!(selected("let 名稱 = 1;", 4, 10), Some("名稱"));
        assert_eq!(selected("let 名稱 = 1;", 10, 4), Some("名稱"));
        assert_eq!(selected("abc", 1, 1), None);
        assert_eq!(selected("名", 0, 1), None, "切在字中間");
        assert_eq!(append("看這個", &format("a.rs", Some("3"), "x")), "看這個\n`a.rs:3`\n> x\n");
        assert_eq!(format("a.rs", None, "x"), "`a.rs`\n> x\n");
    }
}
