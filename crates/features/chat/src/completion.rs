//! 輸入框的補完：游標前面是不是 `/指令` 或 `@檔案`，以及選了之後把哪一段換掉。
//! 注音等輸入法給的全形 `／`、`＠` 也算。

/// 候選清單最多幾項
pub const LIMIT: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Command,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trigger {
    pub kind: Kind,
    /// `/`、`@` 所在的位元組位置
    pub start: usize,
    /// 後面已經打的字
    pub query: String,
}

/// `cursor` 是位元組位置。指令只在訊息開頭才會展開；`@` 前面不能緊接英數字（那是 email 之類的）
#[must_use]
pub fn detect(text: &str, cursor: usize) -> Option<Trigger> {
    let before = text.get(..cursor)?;
    let (start, mark) = before.char_indices().rev().take_while(|(_, one)| !one.is_whitespace()).find(|(_, one)| {
        matches!(one, '@' | '＠') || (matches!(one, '/' | '／') && before.trim_start().starts_with(*one))
    })?;
    let head = before.get(..start)?;
    let kind = if matches!(mark, '@' | '＠') {
        if head.chars().next_back().is_some_and(|one| one.is_ascii_alphanumeric()) {
            return None;
        }
        Kind::File
    } else {
        if !head.trim().is_empty() {
            return None;
        }
        Kind::Command
    };
    let query = before.get(start.saturating_add(mark.len_utf8())..)?.to_owned();
    Some(Trigger { kind, start, query })
}

/// 把觸發字到游標那一段換成選到的項目；回傳新的文字與游標位置
pub fn apply(text: &str, cursor: usize, trigger: &Trigger, choice: &str) -> (String, usize) {
    let mark = match trigger.kind {
        Kind::Command => '/',
        Kind::File => '@',
    };
    let head = text.get(..trigger.start).unwrap_or_default();
    let tail = text.get(cursor..).unwrap_or_default();
    let space = if tail.starts_with(char::is_whitespace) { "" } else { " " };
    let inserted = format!("{head}{mark}{choice}{space}");
    let position = inserted.len();
    (format!("{inserted}{tail}"), position)
}

/// 名稱含查詢字串（不分大小寫）的項目，開頭就符合的排前面
#[must_use]
pub fn rank(all: &[String], query: &str) -> Vec<String> {
    let wanted = query.to_lowercase();
    let mut found: Vec<&String> = all.iter().filter(|one| one.to_lowercase().contains(&wanted)).collect();
    found.sort_by_cached_key(|one| (!one.to_lowercase().starts_with(&wanted), one.len(), one.to_lowercase()));
    found.into_iter().take(LIMIT).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::{Kind, apply, detect, rank};

    #[test]
    fn triggers_follow_position_rules() {
        let cases = [
            ("/rev", Some((Kind::Command, "rev"))),
            ("／rev", Some((Kind::Command, "rev"))),
            ("看 /rev", None),
            ("看 @src/ma", Some((Kind::File, "src/ma"))),
            ("看＠", Some((Kind::File, ""))),
            ("a@b", None),
            ("@done ", None),
            ("", None),
        ];
        for (text, expected) in cases {
            let found = detect(text, text.len());
            assert_eq!(found.as_ref().map(|one| (one.kind, one.query.as_str())), expected, "{text}");
        }
    }

    #[test]
    fn picking_replaces_only_the_token() {
        let text = "看 ＠ma 好嗎";
        let cursor = "看 ＠ma".len();
        let trigger = detect(text, cursor).unwrap();
        assert_eq!(
            apply(text, cursor, &trigger, "src/main.rs"),
            ("看 @src/main.rs 好嗎".to_owned(), "看 @src/main.rs".len())
        );
        let names = ["code-review", "review", "clear"].map(str::to_owned);
        assert_eq!(rank(&names, "rev"), ["review", "code-review"]);
    }
}
