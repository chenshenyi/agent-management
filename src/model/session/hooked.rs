//! 被使用者自己的 `PreToolUse` hook 擋下的動作。跟「需要確認」分開：在終端機接手也一樣過不了。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use am_core::{trf, trn};

/// hook 的理由最多留幾個字
const REASON_LIMIT: usize = 300;

/// 一個被擋下的動作
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocked {
    /// 例：`Bash: git push`
    pub action: String,
    /// hook 說的理由；是別的程式的輸出，只拿來顯示
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

/// 事件裡的內容區塊
fn blocks(event: &Value) -> impl Iterator<Item = &Value> {
    event.pointer("/message/content").and_then(Value::as_array).into_iter().flatten()
}

/// 理由前面是 claude 加的開頭，結束碼 2 的 hook 還有 `[<指令>]: `
fn reason(content: &Value, lead: &str) -> String {
    let text = content.as_str().map_or_else(
        || {
            let parts = content.as_array().into_iter().flatten();
            parts.filter_map(|one| one.get("text")?.as_str()).collect::<Vec<_>>().join(" ")
        },
        str::to_owned,
    );
    let said = text.strip_prefix(lead).unwrap_or(&text);
    let said = said.strip_prefix('[').and_then(|rest| rest.split_once("]: ")).map_or(said, |(_, rest)| rest);
    let words: Vec<&str> = said.split_whitespace().collect();
    words.join(" ").chars().take(REASON_LIMIT).collect()
}

/// 讀 `--output-format stream-json` 的輸出：每個被 hook 擋下的工具呼叫（含 subagent 的）與它的代號。
/// 來源看 `tool_result_meta`，不看工具結果的文字（那是任何指令都印得出來的）。
/// `describe` 把工具名稱與參數寫成一行
pub fn read(text: &str, describe: impl Fn(&Value) -> String) -> Vec<(String, Blocked)> {
    let event = |line: &str| serde_json::from_str::<Value>(line).ok();
    let mut found = Vec::new();
    for value in text.lines().filter(|line| line.contains("\"tool_result_meta\"")).filter_map(event) {
        let metas = value.get("tool_result_meta").and_then(Value::as_array).into_iter().flatten();
        for meta in metas {
            if meta.pointer("/permission_decision/source").and_then(Value::as_str) != Some("hook") {
                continue;
            }
            let Some(id) = meta.get("id").and_then(Value::as_str) else {
                continue;
            };
            let lead = meta.pointer("/permission_decision/hook_framing/lead").and_then(Value::as_str);
            let result = blocks(&value).find(|one| one.get("tool_use_id").and_then(Value::as_str) == Some(id));
            let said = result.and_then(|one| one.get("content"));
            let said = said.map_or_default(|content| reason(content, lead.unwrap_or_default()));
            found.push((id.to_owned(), Blocked { action: String::new(), reason: said }));
        }
    }
    if found.is_empty() {
        return found;
    }
    for value in text.lines().filter(|line| line.contains("\"tool_use\"")).filter_map(event) {
        for block in blocks(&value) {
            let id = block.get("id").and_then(Value::as_str);
            if let Some((_, one)) = found.iter_mut().find(|(wanted, _)| Some(wanted.as_str()) == id) {
                one.action = describe(block);
            }
        }
    }
    found
}

/// 給人看的說明；沒有被擋下的是空的
pub fn notice(blocked: &[Blocked]) -> String {
    if blocked.is_empty() {
        return String::new();
    }
    let heading = trn!(
        count = blocked.len(),
        "Your own hook blocked {count} action. Taking over in a terminal would not get it through either."
            | "Your own hook blocked {count} actions. Taking over in a terminal would not get them through either."
    );
    let lines = blocked.iter().map(|one| {
        if one.reason.is_empty() {
            format!("- {}", one.action)
        } else {
            trf!("- {action} (the hook said: “{reason}”)", action = one.action, reason = one.reason)
        }
    });
    let mut all = vec![heading];
    all.extend(lines);
    all.join("\n")
}
