//! 對話停在哪裡：最後一輪做完了沒有。

use std::fs::File;
use std::io::{BufRead as _, BufReader};
use std::path::Path;

use serde_json::Value;

use super::{command, flag, hidden, question, tagged, text_of};

/// 對話停在哪裡
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ending {
    /// 使用者說的話與 agent 的動作共有幾筆；前後比較就知道有沒有新的進展
    pub activity: usize,
    /// 最後一輪還沒做完：停在使用者的訊息，或停在工具呼叫
    pub unfinished: bool,
}

fn follow(ending: &mut Ending, entry: &Value) {
    if flag(entry, "isSidechain") {
        return;
    }
    let message = entry.get("message");
    let field = |name: &str| message.and_then(|one| one.get(name)).and_then(Value::as_str);
    let unfinished = match entry.get("type").and_then(Value::as_str) {
        // 接續時 Claude Code 自己補的「No response requested.」不是 agent 說的
        Some("assistant") if field("model") == Some("<synthetic>") => return,
        Some("assistant") => !matches!(field("stop_reason"), Some("end_turn" | "stop_sequence" | "refusal")),
        Some("user") => {
            let content = message.and_then(|one| one.get("content"));
            let text = content.and_then(text_of).unwrap_or_default();
            if text.trim_start().starts_with("[Request interrupted") {
                // 使用者自己按 Esc 停的
                ending.unfinished = false;
                return;
            }
            // `/model` 這類本機指令不會讓 agent 做事；會的那種，接著就有 agent 的紀錄
            let result = content.and_then(Value::as_array).is_some_and(|blocks| {
                blocks.iter().any(|one| one.get("type").and_then(Value::as_str) == Some("tool_result"))
            });
            if !result && (question(entry).is_none() || tagged(&text, "command-name").is_some()) {
                return;
            }
            true
        }
        _ => return,
    };
    ending.activity = ending.activity.saturating_add(1);
    ending.unfinished = unfinished;
}

/// 紀錄檔裡使用者與 agent 的每一筆；讀不到時當作沒有對話
fn entries(path: &Path) -> impl Iterator<Item = Value> {
    let lines = File::open(path).into_iter().flat_map(|file| BufReader::new(file).split(b'\n').map_while(Result::ok));
    lines.filter_map(|line| {
        let line = String::from_utf8_lossy(&line);
        let wanted = line.contains("\"type\":\"user\"") || line.contains("\"type\":\"assistant\"");
        wanted.then(|| serde_json::from_str(&line).ok())?
    })
}

#[must_use]
pub fn ending(path: &Path) -> Ending {
    let mut found = Ending::default();
    for entry in entries(path) {
        follow(&mut found, &entry);
    }
    found
}

/// 是不是同一句話：指令寫回來時空白會不一樣
#[must_use]
pub fn same(left: &str, right: &str) -> bool {
    left.split_whitespace().eq(right.split_whitespace())
}

/// 使用者說過幾次 `prompt`；前後比較就知道這次有沒有送到。命令列帶的第一句照原文存，`/` 指令存成標籤
/// （2026-12-24，claude 2.1.356 實測）
#[must_use]
pub fn asked(path: &Path, prompt: &str) -> usize {
    let said = |entry: &Value| {
        let text = entry.get("message").and_then(|one| text_of(one.get("content")?)).unwrap_or_default();
        same(&text, prompt) || command(&text).is_some_and(|one| same(&one, prompt))
    };
    let typed = |entry: &Value| entry.get("type").and_then(Value::as_str) == Some("user") && !hidden(entry);
    entries(path).filter(|entry| typed(entry) && said(entry)).count()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Ending, asked, ending};

    fn line(value: &serde_json::Value) -> String {
        value.to_string()
    }

    fn user(content: &str) -> String {
        line(&serde_json::json!({"type": "user", "message": {"content": content}, "timestamp": "t"}))
    }

    #[test]
    fn a_message_is_recognised_every_time_it_is_said() {
        let command = |arguments: &str| {
            user(&format!(
                "<command-message>goal</command-message>\n<command-name>/goal</command-name>\n            <command-args>{arguments}</command-args>"
            ))
        };
        let hidden = |name: &str, value: serde_json::Value| {
            let mut entry: serde_json::Value = serde_json::from_str(&user("第一行\n第二行")).unwrap();
            entry[name] = value;
            line(&entry)
        };
        let result = serde_json::json!([{"type": "tool_result", "content": "第一行\n第二行"}]);
        let lines = [
            user("第一行\n第二行"),
            hidden("isMeta", true.into()),
            hidden("isSidechain", true.into()),
            hidden("promptSource", "system".into()),
            line(&serde_json::json!({"type": "user", "message": {"content": result}})),
            hidden("promptSource", "typed".into()),
            command("tests pass\nand lint"),
            command("clear"),
            user("<b>粗體</b> 開頭"),
        ];
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.jsonl");
        assert_eq!(asked(&path, "x"), 0);
        fs::write(&path, lines.join("\n")).unwrap();
        let cases = [
            ("第一行\n第二行\n", 2),
            ("第一行", 0),
            ("/goal tests pass\nand lint", 1),
            ("/goal clear", 1),
            ("/goal", 0),
            ("<b>粗體</b> 開頭", 1),
        ];
        for (prompt, times) in cases {
            assert_eq!(asked(&path, prompt), times, "{prompt}");
        }
    }

    #[test]
    fn the_ending_tells_a_cut_off_turn_from_a_finished_one() {
        let said = |model: &str, reason: &str, kind: &str| {
            let content = serde_json::json!([{ "type": kind, "text": "x" }]);
            let message = serde_json::json!({ "model": model, "stop_reason": reason, "content": content });
            line(&serde_json::json!({ "type": "assistant", "message": message }))
        };
        let done = said("m", "end_turn", "text");
        let working = said("m", "tool_use", "text");
        let result = line(
            &serde_json::json!({"type": "user", "message": {"content": [{"type": "tool_result", "content": "ok"}]}}),
        );
        let local = user("<command-name>/model</command-name>");
        let cases = [
            (vec![], 0, false),
            (vec![user("問")], 1, true),
            (vec![user("問"), done.clone()], 2, false),
            // 工具呼叫之間的文字不是做完
            (vec![user("問"), working.clone()], 2, true),
            (vec![user("問"), working.clone(), result], 3, true),
            (vec![user("問"), working, user("[Request interrupted by user for tool use]")], 2, false),
            // 本機指令與 Claude Code 自己補的都不算進展
            (vec![user("問"), done, local, user("<local-command-stdout>x</local-command-stdout>")], 2, false),
            (vec![user("問"), said("<synthetic>", "stop_sequence", "text")], 1, true),
        ];
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.jsonl");
        assert_eq!(ending(&path), Ending::default());
        for (lines, activity, unfinished) in cases {
            fs::write(&path, lines.join("\n")).unwrap();
            assert_eq!(ending(&path), Ending { activity, unfinished }, "{lines:?}");
        }
    }
}
