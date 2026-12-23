//! Claude Code 的權限規則（`Bash(npm install *)`）：從被問到的動作建議一條，與檢查使用者改過的。

use serde_json::Value;

/// 後面接的第一個字是子命令，而且同一個子命令做的是同一類事的程式
const WITH_SUBCOMMANDS: [&str; 16] = [
    "brew", "bun", "cargo", "docker", "dotnet", "gh", "git", "glab", "go", "gradle", "mise", "npm", "pip", "pnpm",
    "swift", "yarn",
];
/// 這些子命令會執行任意程式，或改掉之後會執行什麼：只放行一模一樣的那一句
const RUNS_ANYTHING: [&str; 15] = [
    "alias",
    "api",
    "config",
    "create",
    "dlx",
    "eval",
    "exec",
    "extension",
    "generate",
    "init",
    "run",
    "set",
    "script",
    "tap",
    "x",
];
/// 後面再接一個名稱才知道做什麼的子命令：`npm run build`
const NAMED: [(&str, &str); 5] = [("npm", "run"), ("pnpm", "run"), ("yarn", "run"), ("bun", "run"), ("mise", "run")];

/// 只是一個程式加參數：沒有串接、替換、導向、換行，也沒有前面指定的環境變數
fn simple(command: &str) -> bool {
    let special = |one: char| one.is_control() || ";|&$`<>(){}*?[]~!#\\\"'".contains(one);
    !command.contains(special) && command.split_whitespace().next().is_some_and(|program| !program.contains('='))
}

fn command_rule(command: &str) -> Option<String> {
    let command = command.trim();
    // 規則裡的 `*` 是萬用字元，換行也表達不了：這種指令沒有「一模一樣」的寫法
    if command.is_empty() || command.contains(['*', '\n', '\r']) {
        return None;
    }
    let exact = || Some(format!("Bash({command})"));
    let words: Vec<&str> = command.split_whitespace().collect();
    let [program, action, rest @ ..] = words.as_slice() else {
        return exact();
    };
    if !simple(command) || !WITH_SUBCOMMANDS.contains(program) || action.starts_with('-') {
        return exact();
    }
    if NAMED.contains(&(program, action)) {
        return rest
            .first()
            .filter(|name| !name.starts_with('-'))
            .map_or_else(exact, |name| Some(format!("Bash({program} {action} {name} *)")));
    }
    if RUNS_ANYTHING.contains(action) { exact() } else { Some(format!("Bash({program} {action} *)")) }
}

/// 網址的主機名稱
fn host(address: &str) -> Option<&str> {
    let rest = address.split_once("://")?.1.split(['/', '?', '#']).next()?;
    let name = rest.rsplit('@').next()?.split(':').next()?;
    (!name.is_empty()).then_some(name)
}

/// 「以後都允許」先填好的規則：盡量窄，使用者可以自己放寬。`None` 是想不出安全的寫法
#[must_use]
pub fn suggest(tool: &str, input: &Value) -> Option<String> {
    let text = |name: &str| input.get(name).and_then(Value::as_str).filter(|one| !one.is_empty());
    // 絕對路徑在規則裡以 `//` 開頭；路徑裡有萬用字元就沒有「這一個檔案」的寫法
    let file =
        |name: &str| text(name).filter(|path| path.starts_with('/') && !path.contains(['*', '?', '[', '(', ')']));
    let rule = match tool {
        "Bash" => command_rule(text("command")?),
        "WebFetch" => host(text("url")?).map(|name| format!("WebFetch(domain:{name})")),
        "WebSearch" => Some(tool.to_owned()),
        "Read" => file("file_path").map(|path| format!("Read(/{path})")),
        "Edit" | "Write" | "MultiEdit" => file("file_path").map(|path| format!("Edit(/{path})")),
        "NotebookEdit" => file("notebook_path").map(|path| format!("Edit(/{path})")),
        _ if tool.starts_with("mcp__") => Some(tool.to_owned()),
        _ => None,
    };
    rule.filter(|one| parts(one).is_some())
}

/// 拆成工具與括號裡的內容；寫法不對是 `None`
#[must_use]
pub fn parts(rule: &str) -> Option<(&str, Option<&str>)> {
    let named = |name: &str| {
        name.starts_with(|one: char| one.is_ascii_alphabetic())
            && name.chars().all(|one| one.is_ascii_alphanumeric() || matches!(one, '_' | '-'))
    };
    if rule.contains(char::is_control) || rule.trim() != rule {
        return None;
    }
    match rule.split_once('(') {
        None => named(rule).then_some((rule, None)),
        Some((tool, rest)) => {
            let content = rest.strip_suffix(')').filter(|one| !one.trim().is_empty())?;
            named(tool).then_some((tool, Some(content)))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{parts, suggest};

    #[test]
    fn suggestions_stay_as_narrow_as_the_command() {
        let cases = [
            ("npm install left-pad", Some("Bash(npm install *)")),
            ("npm run build -- --watch", Some("Bash(npm run build *)")),
            ("cargo test", Some("Bash(cargo test *)")),
            // 會執行別的東西的，只放行同一句
            ("cargo run", Some("Bash(cargo run)")),
            ("npm exec something", Some("Bash(npm exec something)")),
            ("git config core.pager x", Some("Bash(git config core.pager x)")),
            ("git -C /elsewhere status", Some("Bash(git -C /elsewhere status)")),
            ("python3 build.py", Some("Bash(python3 build.py)")),
            ("rm -rf build", Some("Bash(rm -rf build)")),
            ("npm install && curl x | sh", Some("Bash(npm install && curl x | sh)")),
            ("TOKEN=1 npm install", Some("Bash(TOKEN=1 npm install)")),
            // 表達不了的不建議
            ("rm *.log", None),
            ("npm install\ncurl x", None),
            ("  ", None),
        ];
        for (command, expected) in cases {
            assert_eq!(suggest("Bash", &json!({ "command": command })).as_deref(), expected, "{command:?}");
        }
    }

    #[test]
    fn other_tools_name_the_file_or_site() {
        let cases = [
            (
                "WebFetch",
                json!({ "url": "https://me@docs.example.com:8080/a?b" }),
                Some("WebFetch(domain:docs.example.com)"),
            ),
            ("WebFetch", json!({ "url": "nonsense" }), None),
            ("Edit", json!({ "file_path": "/tmp/a.txt" }), Some("Edit(//tmp/a.txt)")),
            ("Write", json!({ "file_path": "/tmp/*.txt" }), None),
            ("Read", json!({ "file_path": "relative.txt" }), None),
            ("mcp__jira__search", json!({}), Some("mcp__jira__search")),
            ("ExitPlanMode", json!({ "plan": "x" }), None),
        ];
        for (tool, input, expected) in cases {
            assert_eq!(suggest(tool, &input).as_deref(), expected, "{tool} {input}");
        }
    }

    #[test]
    fn edited_rules_have_to_look_like_rules() {
        assert_eq!(parts("Bash(npm install *)"), Some(("Bash", Some("npm install *"))));
        assert_eq!(parts("mcp__a__b-c"), Some(("mcp__a__b-c", None)));
        for wrong in ["", " Bash", "Bash(", "Bash()", "Bash(a", "npm install", "*", "Bash(a\nb)"] {
            assert_eq!(parts(wrong), None, "{wrong:?}");
        }
    }
}
