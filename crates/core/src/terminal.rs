//! 終端機輸出的文字。

/// 一行畫出來的樣子：去掉顏色代碼與標題之類的控制，`\r` 蓋掉的只留最後畫的
#[must_use]
pub fn plain(line: &str) -> String {
    let mut found = String::new();
    let mut letters = line.chars();
    while let Some(letter) = letters.next() {
        if letter == '\u{1b}' {
            let end: fn(&char) -> bool = match letters.next() {
                // `ESC [ … 字母`
                Some('[') => char::is_ascii_alphabetic,
                // `ESC ] … BEL`，或以 `ESC \` 結尾
                Some(']') => |one| matches!(one, '\u{7}' | '\\'),
                _ => continue,
            };
            letters.by_ref().find(end);
        } else if letter != '\u{feff}' {
            found.push(letter);
        }
    }
    found.rsplit('\r').find(|part| !part.trim().is_empty()).unwrap_or_default().trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn only_what_is_left_on_the_screen_stays() {
        for (line, shown) in [
            ("\u{1b}[31mred\u{1b}[0m  ", "red"),
            ("10%\r50%\r100%\r", "100%"),
            ("\u{1b}]0;title\u{7}text", "text"),
            ("\u{1b}]8;;x\u{1b}\\link", "link"),
            ("  plain", "  plain"),
            ("", ""),
        ] {
            assert_eq!(plain(line), shown, "{line:?}");
        }
    }
}
