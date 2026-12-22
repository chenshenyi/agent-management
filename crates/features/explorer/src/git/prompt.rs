//! 產生 commit message 時送給模型的內容。

use am_core::locale::tr;
use am_core::trf;

/// 送出的 diff 最多幾個位元組
const DIFF_LIMIT: usize = 100 * 1024;

fn truncated(text: &str, limit: usize) -> &str {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text.get(..end).unwrap_or_default()
}

/// `subjects` 是這個 repo 最近的標題，讓語言與寫法跟著走
#[must_use]
pub fn input(subjects: &str, files: &[String], diff: &str) -> String {
    let text = if subjects.trim().is_empty() {
        String::new()
    } else {
        trf!(
            "Recent commit subjects in this repo (follow their language and style):\n{subjects}\n\n",
            subjects = subjects.trim()
        )
    };
    let shown = truncated(diff, DIFF_LIMIT);
    let note = if shown.len() < diff.len() { tr("\n(the diff is too long, the rest is left out)") } else { "" };
    [text, trf!("Changed files:\n{files}\n\ndiff:\n{shown}{note}\n", files = files.join("\n"), shown, note)].concat()
}

/// 模型偶爾把整段包在 code block 裡
#[must_use]
pub fn clean(output: &str) -> String {
    let text = output.trim();
    let inner = text.strip_prefix("```").and_then(|rest| rest.strip_suffix("```"));
    let inner = inner.map(|rest| rest.split_once('\n').map_or(rest, |(_, body)| body));
    inner.unwrap_or(text).trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::{DIFF_LIMIT, clean, input};

    #[test]
    fn long_diffs_are_cut_on_a_character_boundary() {
        let text = input("", &["a".to_owned()], &"中".repeat(DIFF_LIMIT));
        assert!(text.contains("left out") && text.len() < DIFF_LIMIT + 200);
    }

    #[test]
    fn strips_a_surrounding_code_block() {
        assert_eq!(clean("```text\n修正\n\n- a\n```\n"), "修正\n\n- a");
        assert_eq!(clean(" 修正 "), "修正");
    }
}
