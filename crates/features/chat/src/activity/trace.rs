//! 一個背景任務的來龍去脈：從背景執行的輸出（`stream-json`）裡找出交代它的內容、進度與怎麼結束的。

use serde_json::Value;

use super::{Kind, kind, text};

/// 進行到哪裡
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Running,
    Succeeded,
    Failed,
    Stopped,
    /// 不在跑了，紀錄裡沒寫怎麼結束的
    Gone,
}

/// 一個背景任務的紀錄
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trace {
    pub kind: Kind,
    pub description: String,
    /// 完整的指令，或交代 subagent 的內容；紀錄裡沒有時是 `None`
    pub instructions: Option<String>,
    /// subagent 最近在做什麼
    pub doing: String,
    pub stage: Stage,
}

fn ended(status: &str) -> Option<Stage> {
    match status {
        "completed" => Some(Stage::Succeeded),
        "failed" => Some(Stage::Failed),
        "stopped" | "killed" => Some(Stage::Stopped),
        _ => None,
    }
}

/// 呼叫工具的那一行裡的指令
fn command(line: &str, call: &str) -> Option<String> {
    let event = serde_json::from_str::<Value>(line).ok()?;
    let blocks = event.get("message")?.get("content")?.as_array()?;
    let found = blocks.iter().find(|one| text(one, "type") == "tool_use" && text(one, "id") == call)?;
    found.get("input")?.get("command")?.as_str().map(str::to_owned)
}

/// 照順序套用提到這個任務的事件；`listed` 是它有沒有在清單上出現過
fn follow(found: &mut Trace, listed: &mut bool, call: &mut String, event: &Value, id: &str) {
    let subtype = text(event, "subtype");
    if subtype == "background_tasks_changed" {
        let tasks = event.get("tasks").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        if let Some(task) = tasks.iter().find(|one| text(one, "task_id") == id) {
            *listed = true;
            found.kind = kind(task);
            found.description = text(task, "description");
        } else if *listed && found.stage == Stage::Running {
            found.stage = Stage::Gone;
        }
        return;
    }
    if text(event, "task_id") != id {
        return;
    }
    match subtype.as_str() {
        "task_started" => {
            found.kind = kind(event);
            found.description = text(event, "description");
            found.instructions = event.get("prompt").and_then(Value::as_str).map(str::to_owned);
            *call = text(event, "tool_use_id");
        }
        "task_progress" => found.doing = text(event, "description"),
        "task_notification" => found.stage = ended(&text(event, "status")).unwrap_or(found.stage),
        "task_updated" => {
            let status = event.get("patch").map_or_default(|patch| text(patch, "status"));
            found.stage = ended(&status).unwrap_or(found.stage);
        }
        _ => {}
    }
}

/// 從整份輸出找出 `id` 這個任務；沒有提到它是 `None`
#[must_use]
pub fn trace(output: &str, id: &str) -> Option<Trace> {
    let mut found = Trace {
        kind: Kind::Command,
        description: String::new(),
        instructions: None,
        doing: String::new(),
        stage: Stage::Running,
    };
    let (mut listed, mut call) = (false, String::new());
    // 拿掉它的那份清單不會提到它，所以清單每一份都看
    let wanted =
        |line: &&str| line.contains("\"background_tasks_changed\"") || (line.contains("\"task_") && line.contains(id));
    for event in output.lines().filter(wanted).filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        follow(&mut found, &mut listed, &mut call, &event, id);
    }
    if !listed && call.is_empty() {
        return None;
    }
    // 呼叫工具的那一行排在任務開始之前，要知道是哪一次呼叫才找得到
    if found.instructions.is_none() && !call.is_empty() {
        let mut calls = output.lines().filter(|line| line.contains("\"tool_use\"") && line.contains(&call));
        found.instructions = calls.find_map(|line| command(line, &call));
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::{Kind, Stage, trace};

    const CALL: &str = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t0","name":"Bash","input":{"command":"other"}},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"make test \\\n  --all","description":"Run tests"}}]}}"#;
    const LISTED: &str = r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b1","task_type":"local_bash","description":"Run tests","start_time":1}]}"#;
    const STARTED: &str = r#"{"type":"system","subtype":"task_started","task_id":"b1","tool_use_id":"t1","description":"Run tests","task_type":"local_bash"}"#;
    const EMPTY: &str = r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#;

    #[test]
    fn a_command_is_found_by_the_call_that_started_it() {
        let running = [CALL, LISTED, STARTED].join("\n");
        let found = trace(&running, "b1").unwrap();
        assert_eq!((found.kind, found.description.as_str(), found.stage), (Kind::Command, "Run tests", Stage::Running));
        assert_eq!(found.instructions.as_deref(), Some("make test \\\n  --all"));
        assert_eq!(trace(&running, "b2"), None);
        // 沒有呼叫的紀錄：不編一個
        assert_eq!(trace(&[LISTED, STARTED].join("\n"), "b1").unwrap().instructions, None);
    }

    #[test]
    fn the_end_is_what_the_record_says_and_unknown_when_it_says_nothing() {
        let running = [CALL, LISTED, STARTED].join("\n");
        assert_eq!(trace(&format!("{running}\n{EMPTY}"), "b1").unwrap().stage, Stage::Gone);
        for (status, stage) in [
            ("completed", Stage::Succeeded),
            ("failed", Stage::Failed),
            ("stopped", Stage::Stopped),
            ("new", Stage::Gone),
        ] {
            let told =
                format!(r#"{{"type":"system","subtype":"task_notification","task_id":"b1","status":"{status}"}}"#);
            assert_eq!(
                trace(&[&running, &told, EMPTY].map(String::from).join("\n"), "b1").unwrap().stage,
                stage,
                "{status}"
            );
        }
        let killed = r#"{"type":"system","subtype":"task_updated","task_id":"b1","patch":{"status":"killed"}}"#;
        assert_eq!(trace(&[&running, killed].map(String::from).join("\n"), "b1").unwrap().stage, Stage::Stopped);
    }

    #[test]
    fn a_subagent_shows_what_it_was_told_and_its_latest_step() {
        let output = [
            r#"{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"t9","description":"Look","task_type":"local_agent","prompt":"Find it"}"#,
            r#"{"type":"system","subtype":"task_progress","task_id":"a1","description":"Reading a.rs"}"#,
            r#"{"type":"system","subtype":"task_progress","task_id":"a1","description":"Reading b.rs"}"#,
            r#"{"type":"system","subtype":"task_pro"#,
        ]
        .join("\n");
        let found = trace(&output, "a1").unwrap();
        assert_eq!((found.kind, found.doing.as_str()), (Kind::Agent, "Reading b.rs"));
        assert_eq!(found.instructions.as_deref(), Some("Find it"));
    }
}
