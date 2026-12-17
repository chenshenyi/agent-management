//! agent 的結果回報：最後一則訊息裡的 `agent-result` 區塊（docs/formats.md）。

use serde::{Deserialize, Serialize};

const OPENING_FENCE: &str = "```agent-result";
const CLOSING_FENCE: &str = "```";

/// 附加到系統提示詞的回報規則
pub const INSTRUCTIONS: &str = r#"You are running under Agent Management. The user reads only your final report, not your reasoning or intermediate output.
When you finish, or cannot continue without the user, end your reply with exactly one fenced block in this form:

```agent-result
{"status": "done", "summary": "...", "changes": ["..."], "verification": "...", "questions": [], "next_steps": []}
```

Rules:
- The block is valid JSON with no comments. Only these keys are allowed.
- "status" is one of "done", "needs_input", "blocked", "failed".
- "summary" is required and non-empty: what the user needs to know, in the user's language.
- "changes": one entry per file or behaviour you changed. "verification": what you ran and what it showed; say so if you ran nothing.
- "questions" must be non-empty when status is "needs_input". Ask there instead of using an interactive question tool.
- When you find follow-up work you will not do now, record it with the `todo` skill (agent-management:todo) if it is available."#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Done,
    NeedsInput,
    Blocked,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub status: Verdict,
    pub summary: String,
    #[serde(default)]
    pub changes: Vec<String>,
    #[serde(default)]
    pub verification: String,
    #[serde(default)]
    pub questions: Vec<String>,
    #[serde(default)]
    pub next_steps: Vec<String>,
}

/// hook 收下的一次回報。格式不對時 `report` 是 `None`，`raw` 保留原訊息
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivery {
    pub version: u32,
    pub received_at: String,
    pub report: Option<Report>,
    pub problem: Option<String>,
    pub raw: Option<String>,
}

/// 取訊息裡最後一個 `agent-result` 區塊並檢查內容
pub fn parse(message: &str) -> Result<Report, String> {
    let mut block: Option<String> = None;
    let mut open: Option<String> = None;
    for line in message.lines() {
        match open.as_mut() {
            None if line.trim() == OPENING_FENCE => open = Some(String::new()),
            None => {}
            Some(_) if line.trim() == CLOSING_FENCE => block = open.take(),
            Some(body) => {
                body.push_str(line);
                body.push('\n');
            }
        }
    }
    let body = block.ok_or_else(|| "找不到完整的 agent-result 區塊".to_owned())?;
    let report: Report = serde_json::from_str(&body).map_err(|error| format!("agent-result 不符合格式：{error}"))?;
    if report.summary.trim().is_empty() {
        return Err("summary 不可以是空的".to_owned());
    }
    if report.status == Verdict::NeedsInput && report.questions.is_empty() {
        return Err("status 是 needs_input 時 questions 不可以是空的".to_owned());
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::{Verdict, parse};

    fn wrap(json: &str) -> String {
        format!("說明文字\n```agent-result\n{json}\n```\n")
    }

    #[test]
    fn reads_the_last_block() {
        let message =
            [wrap(r#"{"status":"failed","summary":"舊"}"#), wrap(r#"{"status":"done","summary":"新 ``` 符號"}"#)]
                .concat();
        let report = parse(&message).unwrap();
        assert_eq!((report.status, report.summary.as_str()), (Verdict::Done, "新 ``` 符號"));
    }

    #[test]
    fn rejects_bad_reports_with_reason() {
        let cases = [
            ("沒有區塊".to_owned(), "找不到"),
            ("```agent-result\n{}".to_owned(), "找不到"),
            (wrap(r#"{"status":"ok","summary":"x"}"#), "不符合格式"),
            (wrap(r#"{"status":"done","summary":"x","extra":1}"#), "不符合格式"),
            (wrap(r#"{"status":"done","summary":" "}"#), "summary"),
            (wrap(r#"{"status":"needs_input","summary":"x"}"#), "questions"),
        ];
        for (message, reason) in cases {
            let error = parse(&message).unwrap_err();
            assert!(error.contains(reason), "{message:?} -> {error}");
        }
    }
}
