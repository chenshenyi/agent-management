//! 產生 commit message 時送給模型的內容。

use am_core::locale::tr;
use am_core::trf;

/// 送出的 diff 最多幾個位元組
const DIFF_LIMIT: usize = 100 * 1024;
/// commit 訊息、檔案清單與範本各自的上限
const TEXT_LIMIT: usize = 20 * 1024;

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

/// 起草 MR：`messages` 是這個分支的 commit 訊息，`template` 是 repo 的 MR 範本（沒有是空的）
#[must_use]
pub fn request(template: &str, messages: &str, files: &str, diff: &str) -> String {
    let template = if template.trim().is_empty() {
        String::new()
    } else {
        trf!("Template for the description:\n{template}\n\n", template = truncated(template.trim(), TEXT_LIMIT))
    };
    let messages = truncated(messages, TEXT_LIMIT);
    let shown = truncated(diff, DIFF_LIMIT);
    let note = if shown.len() < diff.len() { tr("\n(the diff is too long, the rest is left out)") } else { "" };
    let files = truncated(files, TEXT_LIMIT);
    [
        template,
        trf!("Commit messages:\n{messages}\n\n", messages),
        trf!("Changed files:\n{files}\n\ndiff:\n{shown}{note}\n", files, shown, note),
    ]
    .concat()
}

/// 第一行是標題，其餘是內文
#[must_use]
pub fn split(output: &str) -> (String, String) {
    let text = clean(output);
    let (title, body) = text.split_once('\n').unwrap_or((&text, ""));
    (title.trim_start_matches('#').trim().to_owned(), body.trim().to_owned())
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
    use super::{DIFF_LIMIT, clean, input, request, split};

    #[test]
    fn long_diffs_are_cut_on_a_character_boundary() {
        let text = input("", &["a".to_owned()], &"中".repeat(DIFF_LIMIT));
        assert!(text.contains("left out") && text.len() < DIFF_LIMIT + 200);
    }

    #[test]
    fn a_merge_request_has_a_title_and_a_description() {
        assert_eq!(split("# 加上推送\n\n- a\n- b\n"), ("加上推送".to_owned(), "- a\n- b".to_owned()));
        assert_eq!(split("只有標題"), ("只有標題".to_owned(), String::new()));
        assert!(!request("", "- a", "M\ta", "x").contains("Template"));
        assert!(request("## Why", "- a", "M\ta", "x").starts_with("Template for the description:\n## Why"));
    }

    #[test]
    fn strips_a_surrounding_code_block() {
        assert_eq!(clean("```text\n修正\n\n- a\n```\n"), "修正\n\n- a");
        assert_eq!(clean(" 修正 "), "修正");
    }
}
