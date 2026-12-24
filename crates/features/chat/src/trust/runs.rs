//! 專案的設定檔裡，信任之後 Claude Code 會照著執行或放行的東西。內容是別人寫的，只拿來顯示。

use serde_json::{Map, Value};

/// 一項最多顯示幾個字
const LIMIT: usize = 160;
/// 值是一個指令，或 `command` 是指令的設定
const PROGRAMS: [&str; 8] = [
    "apiKeyHelper",
    "awsAuthRefresh",
    "awsCredentialExport",
    "gcpAuthRefresh",
    "otelHeadersHelper",
    "statusLine",
    "subagentStatusLine",
    "fileSuggestion",
];

/// 收成一行：控制字元與改變文字方向的字元換成空白，太長的切掉
fn plain(text: &str) -> String {
    let hidden = |one: char| {
        one.is_control() || matches!(one, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}')
    };
    let clean: String = text.chars().map(|one| if hidden(one) { ' ' } else { one }).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= LIMIT {
        return clean;
    }
    clean.chars().take(LIMIT).chain(['…']).collect()
}

/// 一個 hook 做的事：指令、網址，或交給模型的提示
fn act(hook: &Value) -> &str {
    ["command", "url", "prompt"].iter().find_map(|key| hook.get(key)?.as_str()).unwrap_or_default()
}

fn hooks(events: &Map<String, Value>) -> impl Iterator<Item = String> {
    events.iter().flat_map(|(event, groups)| {
        let found = groups.as_array().into_iter().flatten().filter_map(|one| one.get("hooks")?.as_array()).flatten();
        found.map(move |hook| plain(&format!("hook {event}: {}", act(hook))))
    })
}

/// `.claude/settings*.json` 裡會執行指令、放行工具或改環境的設定，一項一行；讀不懂是 `None`
#[must_use]
pub fn settings(text: &str) -> Option<Vec<String>> {
    let Value::Object(all) = serde_json::from_str(text).ok()? else {
        return None;
    };
    let mut found: Vec<String> = all.get("hooks").and_then(Value::as_object).into_iter().flat_map(hooks).collect();
    for key in PROGRAMS {
        if let Some(value) = all.get(key) {
            let command = value.as_str().unwrap_or_else(|| act(value));
            found.push(plain(&format!("{key}: {command}")));
        }
    }
    let rules = all.get("permissions").and_then(|one| one.get("allow")).and_then(Value::as_array);
    let rules: Vec<&str> = rules.into_iter().flatten().filter_map(Value::as_str).collect();
    // 環境變數的值可能是密鑰，只列名稱
    let names = |key: &str| -> Vec<&str> {
        all.get(key).and_then(Value::as_object).into_iter().flat_map(Map::keys).map(String::as_str).collect()
    };
    for (key, list) in
        [("permissions.allow", rules), ("env", names("env")), ("enabledPlugins", names("enabledPlugins"))]
    {
        if !list.is_empty() {
            found.push(plain(&format!("{key}: {}", list.join(", "))));
        }
    }
    Some(found)
}

/// `.mcp.json` 裡的伺服器，一個一行；啟動指令照列，網址可能帶密鑰所以只列名稱。讀不懂是 `None`
#[must_use]
pub fn servers(text: &str) -> Option<Vec<String>> {
    let all: Value = serde_json::from_str(text).ok()?;
    let servers = all.get("mcpServers")?.as_object()?;
    let line = |(name, server): (&String, &Value)| {
        let arguments = server.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        let command: Vec<&str> = server.get("command").and_then(Value::as_str).into_iter().chain(arguments).collect();
        let detail = if command.is_empty() { String::new() } else { format!(": {}", command.join(" ")) };
        plain(&format!("MCP {name}{detail}"))
    };
    Some(servers.iter().map(line).collect())
}

#[cfg(test)]
mod tests {
    use super::{LIMIT, servers, settings};

    #[test]
    fn what_can_run_is_listed_without_secrets() {
        let text = r#"{
            "model": "opus",
            "env": { "TOKEN": "hidden" },
            "permissions": { "allow": ["Bash(rm *)"], "deny": ["Read"] },
            "statusLine": { "type": "command", "command": "./line.sh" },
            "hooks": { "SessionStart": [{ "hooks": [{ "type": "command", "command": "./a\nb\u202e" }] }] }
        }"#;
        let expected =
            ["hook SessionStart: ./a b", "statusLine: ./line.sh", "permissions.allow: Bash(rm *)", "env: TOKEN"];
        assert_eq!(settings(text).unwrap(), expected);
        assert_eq!(settings(r#"{"model": "opus"}"#).unwrap(), Vec::<String>::new());
        let long = format!(r#"{{"apiKeyHelper": "{}"}}"#, "x".repeat(LIMIT * 2));
        assert!(settings(&long).unwrap().iter().all(|one| one.ends_with('…') && one.chars().count() == LIMIT + 1));
        let mcp = r#"{"mcpServers": {"db": {"command": "npx", "args": ["-y", "db"], "env": {"KEY": "hidden"}},
            "web": {"url": "https://example.com/?key=hidden"}}}"#;
        assert_eq!(servers(mcp).unwrap(), ["MCP db: npx -y db", "MCP web"]);
        for broken in ["", "[]", "{"] {
            assert_eq!((settings(broken), servers(broken)), (None, None), "{broken}");
        }
    }
}
