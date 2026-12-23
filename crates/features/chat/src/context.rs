//! 一段對話用掉多少 context：平常從對話紀錄的用量算，細項讀 `/context` 印的表格。

use serde_json::Value;

/// `/context` 的一類
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    /// Claude Code 給的英文名稱
    pub name: String,
    pub tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breakdown {
    pub model: String,
    pub used: u64,
    pub window: u64,
    /// 占用 context 的各類；還沒載入的（deferred）與剩餘空間不算
    pub categories: Vec<Category>,
}

/// `134`、`28.7k`、`1m`
fn tokens(text: &str) -> Option<u64> {
    let text = text.trim();
    let (number, unit) = match text.char_indices().last()? {
        (end, 'k') => (text.get(..end)?, 1_000),
        (end, 'm') => (text.get(..end)?, 1_000_000),
        _ => (text, 1),
    };
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    let mut total = whole.parse::<u64>().ok()?.checked_mul(unit)?;
    let mut place = unit;
    for digit in fraction.chars() {
        place = place.checked_div(10)?;
        total = total.checked_add(place.checked_mul(digit.to_digit(10)?.into())?)?;
    }
    Some(total)
}

/// 讀 `/context` 的 markdown；格式不認得回傳 `None`
#[must_use]
pub fn parse(markdown: &str) -> Option<Breakdown> {
    let field = |name: &str| markdown.lines().find_map(|line| line.trim().strip_prefix(name)).map(str::trim);
    let (used, rest) = field("**Tokens:**")?.split_once('/')?;
    let window = tokens(rest.split('(').next()?)?;
    let rows = markdown.lines().skip_while(|line| !line.starts_with("| Category")).skip(2);
    let categories = rows.map_while(|line| {
        let mut cells = line.strip_prefix('|')?.split('|').map(str::trim);
        Some(Category { name: cells.next()?.to_owned(), tokens: tokens(cells.next()?)? })
    });
    let loaded = |name: &str| !name.ends_with("(deferred)") && !matches!(name, "Free space" | "Autocompact buffer");
    Some(Breakdown {
        model: field("**Model:**").unwrap_or_default().to_owned(),
        used: tokens(used)?,
        window,
        categories: categories.filter(|one| loaded(&one.name)).collect(),
    })
}

/// 背景執行的輸出最後寫著每個模型的 context 上限；取主要對話用的那個模型
#[must_use]
pub fn window(output: &str) -> Option<u64> {
    let events = || output.lines().rev().filter_map(|line| serde_json::from_str::<Value>(line).ok());
    let main = events().find_map(|event| {
        let own = event.get("parent_tool_use_id").is_none_or(Value::is_null);
        let model = event.get("message")?.get("model")?.as_str()?.to_owned();
        (own && model != "<synthetic>").then_some(model)
    });
    let models =
        events().find_map(|event| event.get("modelUsage")?.as_object().filter(|all| !all.is_empty()).cloned())?;
    let size = |one: &Value| one.get("contextWindow").and_then(Value::as_u64);
    main.and_then(|name| size(models.get(&name)?)).or_else(|| models.values().filter_map(size).max())
}

/// 這一筆對話紀錄之後 context 有多少 token；跟用量無關的紀錄是 `None`
pub(crate) fn after(entry: &Value) -> Option<u64> {
    let count = |of: &Value, name: &str| of.get(name).and_then(Value::as_u64).unwrap_or_default();
    if entry.get("subtype").and_then(Value::as_str) == Some("compact_boundary") {
        return entry.get("compactMetadata")?.get("postTokens")?.as_u64();
    }
    if entry.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let usage = entry.get("message")?.get("usage")?;
    let parts = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"];
    Some(parts.iter().map(|name| count(usage, name)).fold(0, u64::saturating_add)).filter(|total| *total > 0)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{after, parse, tokens, window};

    #[test]
    fn sizes_are_read_exactly() {
        let cases = [
            ("134", Some(134)),
            ("28.7k", Some(28_700)),
            ("1m", Some(1_000_000)),
            ("1.25m", Some(1_250_000)),
            ("", None),
            ("k", None),
        ];
        for (text, expected) in cases {
            assert_eq!(tokens(text), expected, "{text:?}");
        }
    }

    #[test]
    fn the_table_keeps_what_fills_the_context() {
        let text = "## Context Usage\n\n**Model:** claude-haiku-5-5  \n**Tokens:** 28.7k / 200k (14%)\n\n### Estimated usage by category\n\n| Category | Tokens | Percentage |\n|----------|--------|------------|\n| System prompt | 3.6k | 0.4% |\n| MCP tools (deferred) | 22.3k | 2.2% |\n| Messages | 2.3k | 0.2% |\n| Free space | 938.3k | 93.8% |\n\n### MCP Tools\n\n| Tool | Server | Tokens |\n|---|---|---|\n| a | b | 134 |\n";
        let found = parse(text).unwrap();
        assert_eq!((found.model.as_str(), found.used, found.window), ("claude-haiku-5-5", 28_700, 200_000));
        let rows: Vec<_> = found.categories.iter().map(|one| (one.name.as_str(), one.tokens)).collect();
        assert_eq!(rows, [("System prompt", 3_600), ("Messages", 2_300)]);
        assert_eq!(parse("/context isn't available in this environment."), None);
    }

    #[test]
    fn the_window_is_the_one_of_the_main_model() {
        let assistant = |model: &str, parent: Option<&str>| {
            json!({"type": "assistant", "parent_tool_use_id": parent, "message": {"model": model}}).to_string()
        };
        let result = json!({"type": "result", "result": "", "modelUsage": {"small": {"contextWindow": 200_000}, "big": {"contextWindow": 1_000_000}}});
        let output = [assistant("small", None), assistant("big", Some("tool")), result.to_string()].join("\n");
        assert_eq!(window(&output), Some(200_000));
        assert_eq!(window(&result.to_string()), Some(1_000_000));
        assert_eq!(window(""), None);
    }

    #[test]
    fn compacting_and_subagents_do_not_confuse_the_count() {
        let usage = json!({"input_tokens": 2, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 1000, "output_tokens": 10});
        assert_eq!(after(&json!({"type": "assistant", "message": {"usage": usage}})), Some(1112));
        assert_eq!(after(&json!({"type": "assistant", "isSidechain": true, "message": {"usage": usage}})), None);
        assert_eq!(after(&json!({"subtype": "compact_boundary", "compactMetadata": {"postTokens": 8332}})), Some(8332));
        assert_eq!(after(&json!({"type": "user", "message": {"content": "hi"}})), None);
    }
}
