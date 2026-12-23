//! 背景執行時的權限確認：claude 需要確認時呼叫本程式的 MCP 工具，本程式等使用者回答。
//! 這裡是檔案格式與 MCP（JSON-RPC 一行一則）訊息的純函式。

use crate::rules::{parts, suggest};
use am_core::locale::{Msg, msg};
use am_core::trf;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// 等回答的那一個請求（`state/sessions/<id>/ask.json`）
pub const ASK: &str = "ask.json";
/// 使用者的回答（`answer.json`）
pub const ANSWER: &str = "answer.json";
/// MCP 伺服器與工具的名稱；claude 看到的工具是 `mcp__<伺服器>__<工具>`
pub const SERVER: &str = "agent-management";
pub const TOOL: &str = "approve";
/// 給使用者看的內容最多幾個字
const SHOWN_CHARS: usize = 4000;
/// 只規劃時 claude 寫好計畫會呼叫的工具
pub const PLAN_TOOL: &str = "ExitPlanMode";
const PLANNED: Msg = msg(
    "The plan is now shown to the user for review. End your turn here: the user will either approve it or tell you what to change.",
);
const DENIED: Msg = msg("The user pressed Deny in Agent Management");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    /// 這一次請求的代號；回答要對得上，才不會答到下一個
    pub id: String,
    pub tool: String,
    /// 要做的事的完整內容
    pub detail: String,
    /// 「以後都允許」先填好的規則；想不出安全的寫法就沒有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

impl Ask {
    #[must_use]
    pub fn text(&self) -> String {
        trf!("{tool}: {detail}", tool = self.tool, detail = self.detail)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub id: String,
    pub allow: bool,
    /// 這次執行剩下的時間也照這條規則放行，不再問一次
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

/// `claude` 的 `--mcp-config`：用 `program approval-server <session>` 起伺服器
#[must_use]
pub fn mcp_config(program: &str, session: &str) -> String {
    let server = json!({ "command": program, "args": ["approval-server", session] });
    json!({ "mcpServers": { SERVER: server } }).to_string()
}

/// 無頭執行要多帶的參數
#[must_use]
pub fn args(program: &str, session: &str) -> [String; 6] {
    [
        "--permission-prompts".to_owned(),
        "host".to_owned(),
        "--permission-prompt-tool".to_owned(),
        format!("mcp__{SERVER}__{TOOL}"),
        "--mcp-config".to_owned(),
        mcp_config(program, session),
    ]
}

/// 收到一則訊息要怎麼做
#[derive(Debug, PartialEq, Eq)]
pub enum Incoming {
    /// 直接回這個
    Reply(String),
    /// 要問使用者：回答後用 `respond`
    Ask { request: Value, ask: Ask, input: Value },
    /// 通知之類不用回的
    Ignore,
}

fn reply(request: &Value, result: &Value) -> String {
    json!({ "jsonrpc": "2.0", "id": request, "result": result }).to_string()
}

fn detail(input: &Value) -> String {
    let text = ["command", "file_path", "url", "pattern", "path"]
        .iter()
        .find_map(|key| input.get(*key).and_then(Value::as_str))
        .map_or_else(|| input.to_string(), str::to_owned);
    if text.chars().count() <= SHOWN_CHARS {
        return text;
    }
    let head: String = text.chars().take(SHOWN_CHARS).collect();
    trf!("{head}… (too long, the rest is not shown; deny it if you need to see everything)", head)
}

pub fn handle(line: &str) -> Incoming {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Incoming::Ignore;
    };
    let Some(request) = message.get("id").cloned() else {
        return Incoming::Ignore;
    };
    let params = message.get("params").cloned().unwrap_or_default();
    match message.get("method").and_then(Value::as_str) {
        Some("initialize") => Incoming::Reply(reply(
            &request,
            &json!({ "protocolVersion": params.get("protocolVersion"), "capabilities": { "tools": {} },
                     "serverInfo": { "name": SERVER, "version": "1" } }),
        )),
        Some("tools/list") => Incoming::Reply(reply(
            &request,
            &json!({ "tools": [{ "name": TOOL, "description": "Ask the user to approve a tool call",
                     "inputSchema": { "type": "object", "properties": { "tool_name": { "type": "string" },
                     "input": { "type": "object" }, "tool_use_id": { "type": "string" } } } }] }),
        )),
        Some("tools/call") => {
            let arguments = params.get("arguments").cloned().unwrap_or_default();
            let text = |key: &str| arguments.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
            let input = arguments.get("input").cloned().unwrap_or_default();
            if text("tool_name") == PLAN_TOOL {
                return Incoming::Reply(decided(&request, &json!({ "behavior": "deny", "message": PLANNED.tr() })));
            }
            let id = format!("{request}-{}", text("tool_use_id"));
            let ask =
                Ask { id, tool: text("tool_name"), detail: detail(&input), rule: suggest(&text("tool_name"), &input) };
            Incoming::Ask { request, ask, input }
        }
        _ => Incoming::Reply(reply(&request, &json!({}))),
    }
}

/// 使用者回答之後給 claude 的結果
#[must_use]
pub fn respond(request: &Value, input: &Value, answer: &Answer) -> String {
    if !answer.allow {
        return decided(request, &json!({ "behavior": "deny", "message": DENIED.tr() }));
    }
    let mut decision = json!({ "behavior": "allow", "updatedInput": input });
    // 只在這次執行有效，Claude Code 不會寫進它的設定檔
    if let Some((tool, content)) = answer.rule.as_deref().and_then(parts) {
        let rule =
            content.map_or_else(|| json!({ "toolName": tool }), |one| json!({ "toolName": tool, "ruleContent": one }));
        let update = json!({ "type": "addRules", "rules": [rule], "behavior": "allow", "destination": "session" });
        if let Some(fields) = decision.as_object_mut() {
            fields.insert("updatedPermissions".to_owned(), json!([update]));
        }
    }
    decided(request, &decision)
}

fn decided(request: &Value, decision: &Value) -> String {
    reply(request, &json!({ "content": [{ "type": "text", "text": decision.to_string() }] }))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{Answer, Incoming, args, handle, respond};

    #[test]
    fn a_finished_plan_is_never_approved_by_itself() {
        let call = r#"{"id":4,"method":"tools/call","params":{"arguments":{"tool_name":"ExitPlanMode","input":{"plan":"x"}}}}"#;
        let Incoming::Reply(text) = handle(call) else {
            panic!("計畫不當成權限確認");
        };
        assert!(text.contains("deny") && !text.contains("allow"), "{text}");
    }

    #[test]
    fn a_tool_call_becomes_a_question_and_the_answer_goes_back() {
        let call = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"approve","arguments":{"tool_name":"Bash","input":{"command":"rm x","description":"d"},"tool_use_id":"t1"}}}"#;
        let Incoming::Ask { request, ask, input } = handle(call) else {
            panic!("要問使用者");
        };
        assert_eq!((ask.id.as_str(), ask.text().as_str()), ("2-t1", "Bash: rm x"));
        for (allow, behavior) in [(true, "allow"), (false, "deny")] {
            let given = Answer { id: ask.id.clone(), allow, rule: Some("Bash(rm x)".to_owned()) };
            let answer: Value = serde_json::from_str(&respond(&request, &input, &given)).unwrap();
            let text = answer["result"]["content"][0]["text"].as_str().unwrap();
            let decision: Value = serde_json::from_str(text).unwrap();
            assert_eq!(decision["behavior"], behavior);
            // 拒絕時不能順便放行
            let added = &decision["updatedPermissions"][0]["rules"][0]["ruleContent"];
            assert_eq!(added.as_str(), allow.then_some("rm x"));
            assert_eq!(answer["id"], json!(2));
        }
        assert_eq!(handle(r#"{"method":"notifications/initialized"}"#), Incoming::Ignore);
        let long = json!({ "id": 3, "method": "tools/call", "params": { "arguments": { "input": { "command": "a".repeat(5000) } } } });
        let Incoming::Ask { ask: cut, .. } = handle(&long.to_string()) else {
            panic!();
        };
        assert!(cut.detail.ends_with("everything)") && cut.detail.chars().count() < 4100);
        assert!(args("am", "s").contains(&"mcp__agent-management__approve".to_owned()));
    }
}
