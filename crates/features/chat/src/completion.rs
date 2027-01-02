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
    /// 不在訊息開頭
    pub inline: bool,
}

/// `/` 前面可以是什麼：空白，或中文標點與開頭的括號（中文不習慣在標點後面空格）。
/// 其他的是路徑、網址或「他/她」這種寫法
fn opens(before: Option<char>) -> bool {
    let marks = ['，', '。', '、', '；', '：', '！', '？', '（', '「', '『', '《', '【', '(', '"', '“'];
    before.is_none_or(|one| one.is_whitespace() || marks.contains(&one))
}

/// `cursor` 是位元組位置。訊息開頭的 `/` 會直接執行；中間的是請 agent 用那個技能（[`Trigger::inline`]）。
/// `@` 前面不能緊接英數字（那是 email 之類的）
#[must_use]
pub fn detect(text: &str, cursor: usize) -> Option<Trigger> {
    let before = text.get(..cursor)?;
    let previous = |at: usize| before.get(..at).and_then(|head| head.chars().next_back());
    let marks = before.char_indices().rev().take_while(|(_, one)| !one.is_whitespace());
    let (start, mark) = { marks }.find(|(at, one)| match one {
        '@' | '＠' => true,
        '/' | '／' => opens(previous(*at)),
        _ => false,
    })?;
    let query = before.get(start.saturating_add(mark.len_utf8())..)?.to_owned();
    let kind = if matches!(mark, '@' | '＠') {
        if previous(start).is_some_and(|one| one.is_ascii_alphanumeric()) {
            return None;
        }
        Kind::File
    } else {
        // 後面還有斜線的是絕對路徑
        if query.contains(['/', '／']) {
            return None;
        }
        Kind::Command
    };
    let inline = before.get(..start).is_some_and(|head| !head.trim().is_empty());
    Some(Trigger { kind, start, query, inline })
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
            ("看 /rev", Some((Kind::Command, "rev"))),
            ("改好之後，/", Some((Kind::Command, ""))),
            ("（／rev", Some((Kind::Command, "rev"))),
            ("/Users/me", None),
            ("看 /usr/lo", None),
            ("https://a", None),
            ("他/她", None),
            ("src/ma", None),
            ("and / or", None),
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
    fn only_a_command_at_the_start_runs_by_itself() {
        let inline = |text: &str| detect(text, text.len()).map(|one| one.inline);
        assert_eq!([inline("/rev"), inline("  /rev"), inline("先看，/rev")], [Some(false), Some(false), Some(true)]);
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
