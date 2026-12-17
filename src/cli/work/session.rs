//! session 的命令。

use std::env;
use std::io::{self, Read as _};
use std::path::PathBuf;
use std::slice;

use clap::Args;
use serde_json::{Value, json};

use crate::actions::session::Launch;
use crate::actions::session::{open as terminal, past, run as headless};
use crate::actions::{Context, session, snapshot};
use crate::cli::output::Output;
use crate::model::session::report::{Delivery, Report};
use crate::model::session::{Session, State, hook as stop_hook};
use crate::system::problem::{Outcome, Problem};

#[derive(Debug, Args)]
pub struct New {
    /// 任務內容
    prompt: Option<String>,
    /// 資料夾、repo 或 worktree；省略時用目前的資料夾
    #[arg(long)]
    dir: Option<PathBuf>,
    #[arg(long, default_value = "")]
    title: String,
    /// 直接在終端機開，任務當第一句話
    #[arg(long)]
    terminal: bool,
    /// 附帶檔案或圖片（可以重複）
    #[arg(long)]
    attach: Vec<PathBuf>,
}

const fn launched(launch: Option<Launch>) -> (&'static str, Option<&'static str>) {
    match launch {
        None => ("none", None),
        Some(Launch::Background) => ("background", None),
        Some(Launch::Terminal) => ("terminal", None),
        Some(Launch::Untrusted) => ("untrusted", Some("這個資料夾還沒在 Claude Code 信任過，改在終端機開啟")),
    }
}

pub fn new(context: &Context, output: Output, new: New) -> Outcome {
    let current = || env::current_dir().map_err(|error| Problem::Fatal(format!("讀不到目前的資料夾：{error}")));
    let directory = new.dir.map_or_else(current, Ok)?;
    let prompt = new.prompt.unwrap_or_default();
    let created = session::create(context, &directory, &new.title, &prompt)?;
    let launch = if new.terminal {
        Some(session::view(context, &created, &prompt, &new.attach)?)
    } else if prompt.trim().is_empty() {
        None
    } else {
        Some(session::dispatch(context, &created, &prompt, &new.attach)?)
    };
    let (name, note) = launched(launch);
    let mut lines = vec![format!("{}  {}", created.short_id(), created.directory.display())];
    lines.extend(note.map(str::to_owned));
    output.emit(&json!({ "id": created.id, "directory": created.directory, "launch": name }), &lines);
    Ok(())
}

pub fn send(context: &Context, output: Output, id: &str, prompt: &str, attach: &[PathBuf]) -> Outcome {
    let found = context.store.find(id)?;
    let (name, note) = launched(Some(session::dispatch(context, &found, prompt, attach)?));
    let lines: Vec<String> = note.map(str::to_owned).into_iter().collect();
    output.emit(&json!({ "id": found.id, "launch": name }), &lines);
    Ok(())
}

fn states(context: &Context) -> Outcome<Vec<(Session, State)>> {
    context.store.list()?.into_iter().map(|one| context.store.state(&one.id).map(|state| (one, state))).collect()
}

fn summary(session: &Session, state: State) -> Value {
    json!({
        "id": session.id, "title": session.title, "state": state.name(),
        "directory": session.directory, "created_at": session.created_at,
    })
}

pub fn list(context: &Context, output: Output) -> Outcome {
    let all = states(context)?;
    let value = all.iter().map(|(one, state)| summary(one, *state)).collect();
    let lines: Vec<String> =
        all.iter().map(|(one, state)| format!("{}  {}  {}", one.short_id(), state.label(), one.title)).collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

fn report_lines(report: &Report) -> Vec<String> {
    let mut lines = vec![format!("\n{}", report.summary)];
    let sections = [("改動", &report.changes), ("問題", &report.questions), ("下一步", &report.next_steps)];
    for (heading, items) in sections.into_iter().filter(|(_, items)| !items.is_empty()) {
        lines.push(format!("\n{heading}："));
        lines.extend(items.iter().map(|item| format!("- {item}")));
    }
    if !report.verification.is_empty() {
        lines.push(format!("\n驗證：{}", report.verification));
    }
    lines
}

pub fn show(context: &Context, output: Output, id: &str) -> Outcome {
    let found = context.store.find(id)?;
    let state = context.store.state(&found.id)?;
    let current = context.store.delivery(&found.id)?;
    let previous = context.store.previous(&found.id)?.and_then(|one| one.report);
    let log = match state {
        State::Failed => context.store.log_tail(&found.id),
        State::NeedsApproval => context.store.approval_notice(&found.id),
        State::Running
        | State::InTerminal
        | State::Done
        | State::NeedsInput
        | State::Blocked
        | State::NoReport
        | State::Interrupted
        | State::Idle => String::new(),
    };

    let mut lines =
        vec![format!("{}  {}", found.title, state.label()), format!("工作目錄：{}", found.directory.display())];
    let mut value = summary(&found, state);
    if let Some(object) = value.as_object_mut() {
        let report = current.as_ref().and_then(|one| one.report.as_ref());
        object.insert("report".to_owned(), json!(report));
        object.insert("previous_report".to_owned(), json!(previous.as_ref().filter(|_| report.is_none())));
        object.insert("problem".to_owned(), json!(current.as_ref().and_then(|one| one.problem.as_ref())));
        object.insert("log".to_owned(), json!(log));
    }
    if !log.is_empty() {
        lines.push(format!("\n{log}"));
    }
    match current {
        Some(Delivery { report: Some(report), .. }) => lines.extend(report_lines(&report)),
        other => {
            if let Some(delivery) = other {
                lines.extend(delivery.problem.map(|problem| format!("\n{problem}")));
                lines.extend(delivery.raw);
            }
            if let Some(report) = previous {
                lines.push("\n以下是上一次的回報".to_owned());
                lines.extend(report_lines(&report));
            }
        }
    }
    output.emit(&value, &lines);
    Ok(())
}

pub fn open(context: &Context, id: &str, stop: bool) -> Outcome {
    terminal::open(context, &context.store.find(id)?, stop)
}

pub fn stop(context: &Context, id: &str) -> Outcome {
    terminal::stop(context, &context.store.find(id)?)
}

pub fn remove(context: &Context, id: &str) -> Outcome {
    session::remove(context, &context.store.find(id)?)
}

fn directory_or_current(dir: Option<PathBuf>) -> Outcome<PathBuf> {
    dir.map_or_else(|| env::current_dir().map_err(|error| Problem::Fatal(format!("讀不到目前的資料夾：{error}"))), Ok)
}

pub fn history(context: &Context, output: Output, dir: Option<PathBuf>, limit: usize) -> Outcome {
    let entries = past::history(context, &directory_or_current(dir)?, limit)?;
    let value = entries
        .iter()
        .map(|one| json!({ "id": one.past.id, "title": one.past.title, "preview": one.past.preview, "modified": one.modified_label(), "managed": one.managed }))
        .collect();
    let lines: Vec<String> = entries
        .iter()
        .map(|one| {
            let mark = if one.managed { "已管理" } else { "" };
            format!("{}  {}  {mark}  {}", one.past.id, one.modified_label(), one.past.title)
        })
        .collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

pub fn forget(context: &Context, id: &str, dir: Option<PathBuf>) -> Outcome {
    past::forget(context, &directory_or_current(dir)?, id)
}

pub fn adopt(context: &Context, output: Output, id: &str, dir: Option<PathBuf>, title: Option<&str>) -> Outcome {
    let adopted = past::adopt(context, &directory_or_current(dir)?, id, title)?;
    output.emit(
        &json!({ "id": adopted.id, "title": adopted.title }),
        &[format!("{}  {}", adopted.short_id(), adopted.title)],
    );
    Ok(())
}

pub fn rename(context: &Context, output: Output, id: &str, title: &str) -> Outcome {
    let renamed = session::rename(context, &context.store.find(id)?, title)?;
    output.emit(
        &json!({ "id": renamed.id, "title": renamed.title }),
        &[format!("{} {}", renamed.short_id(), renamed.title)],
    );
    Ok(())
}

pub fn options(context: &Context, output: Output, id: &str, model: Option<&str>, effort: Option<&str>) -> Outcome {
    let found = context.store.find(id)?;
    let current =
        if model.is_some() || effort.is_some() { session::set_options(context, &found, model, effort)? } else { found };
    let shown = |own: &Option<String>, setting: &str| own.clone().unwrap_or_else(|| setting.to_owned());
    let used_model = shown(&current.model, context.config.claude.model.as_deref().unwrap_or_default());
    let used_effort = shown(&current.effort, &context.config.claude.effort);
    output.emit(
        &json!({ "id": current.id, "model": used_model, "effort": used_effort, "own_model": current.model, "own_effort": current.effort }),
        &[format!("{} 模型 {} · effort {}", current.short_id(), or_default(&used_model), or_default(&used_effort))],
    );
    Ok(())
}

const fn or_default(value: &str) -> &str {
    if value.is_empty() { "預設" } else { value }
}

pub fn snapshots(context: &Context, output: Output, id: &str) -> Outcome {
    let turns = snapshot::turns(context, &context.store.find(id)?)?;
    let value = turns
        .iter()
        .map(|turn| json!({ "changes": turn.changes, "title": turn.commit.subject, "message": turn.commit.message, "when": turn.commit.when }))
        .collect();
    let lines: Vec<String> = turns
        .iter()
        .map(|turn| {
            let mark = turn
                .changes
                .as_deref()
                .map_or_else(|| "（沒有改動）".to_owned(), |hash| hash.chars().take(7).collect());
            format!("{mark}  {}  {}", turn.commit.when, turn.commit.subject)
        })
        .collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

pub fn run(context: &Context, id: &str) -> Outcome {
    headless::execute(context, id)
}

pub fn attach(context: &Context, id: &str) -> Outcome {
    terminal::attach(context, id)
}

pub fn hook(context: &Context, output: Output, id: &str, enforce: bool) -> Outcome {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).map_err(|error| Problem::Fatal(format!("讀取 hook 輸入失敗：{error}")))?;
    if let Some(response) = stop_hook::handle(&context.store, id, enforce, &input)? {
        // hook 的回應本身就是 JSON，不受 --json 影響
        output.emit(&Value::Null, slice::from_ref(&response));
    }
    Ok(())
}
