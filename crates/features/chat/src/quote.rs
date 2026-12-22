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

/// `text` 剛好是一段 [`format`] 寫的引用時，回傳給標籤用的短名稱（`檔名:行號`）
#[must_use]
pub fn label(text: &str) -> Option<&str> {
    let (place, quoted) = text.strip_prefix('`')?.split_once("`\n> ")?;
    let single = !quoted.strip_suffix('\n').unwrap_or(quoted).contains('\n');
    let name = place.rsplit_once('/').map_or(place, |(_, name)| name);
    (single && !name.is_empty() && !place.contains(['`', '\n'])).then_some(name)
}

/// 接在輸入框原本的文字後面：前面有字就先換行
#[must_use]
pub fn append(draft: &str, added: &str) -> String {
    if draft.is_empty() || draft.ends_with('\n') { format!("{draft}{added}") } else { format!("{draft}\n{added}") }
}

/// 放進 code block；圍欄比裡面的都長，內容才不會提早結束它、冒充成使用者說的話
#[must_use]
pub fn fenced(text: &str) -> String {
    let mut fence = "```".to_owned();
    while text.contains(&fence) {
        fence.push('`');
    }
    format!("{fence}\n{text}\n{fence}")
}

#[cfg(test)]
mod tests {
    use super::{append, format, label, selected};

    #[test]
    fn selection_offsets_work_in_either_direction_and_on_char_boundaries() {
        assert_eq!(selected("let 名稱 = 1;", 4, 10), Some("名稱"));
        assert_eq!(selected("let 名稱 = 1;", 10, 4), Some("名稱"));
        assert_eq!(selected("abc", 1, 1), None);
        assert_eq!(selected("名", 0, 1), None, "切在字中間");
        assert_eq!(append("看這個", &format("a.rs", Some("3"), "x")), "看這個\n`a.rs:3`\n> x\n");
        assert_eq!(format("a.rs", None, "x"), "`a.rs`\n> x\n");
    }

    #[test]
    fn only_a_whole_quote_block_gets_a_label() {
        assert_eq!(label(&format("src/a.rs", Some("3"), "x")), Some("a.rs:3"));
        assert_eq!(label(&format("a.rs", None, "`y`")), Some("a.rs"));
        assert_eq!(label("看這個\n`a.rs:3`\n> x\n"), None);
        assert_eq!(label("`a.rs:3`\n> x\n再改一下"), None);
        assert_eq!(label("`code` 是什麼"), None);
    }
}
