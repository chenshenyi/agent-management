//! 看很多個 session 的狀態，與等它們做完：給巡檢腳本與派工的 agent 用。

use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Args, Subcommand};
use jiff::Timestamp;
use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::session::peers::wait::{Until, wait as wait_for};
use crate::actions::worktree;
use crate::cli::folder;
use crate::cli::output::Output;
use crate::model::quick::schedule::parse_duration;
use crate::model::session::{Session, State, claude};
use am_chat::transcripts;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 清單裡最後一則回覆最多幾個字
const REPLY_CHARS: usize = 200;

#[derive(Debug, Subcommand)]
pub enum Watch {
    /// List sessions
    List(List),
    /// Wait until one of these sessions stops, finishes or needs the user; fails with exit code 3 when the time is up
    Wait(Wait),
}

pub fn watch(context: &Context, output: Output, action: Watch) -> Outcome {
    match action {
        Watch::List(args) => list(context, output, args),
        Watch::Wait(args) => wait(context, output, &args),
    }
}

#[derive(Debug, Args)]
pub struct List {
    /// Only sessions working in this folder or below it
    #[arg(long)]
    dir: Option<PathBuf>,
    /// Only these states, separated by commas, such as `running,idle` (the names `--json` prints)
    #[arg(long, value_delimiter = ',')]
    state: Vec<String>,
}

#[derive(Debug, Args)]
pub struct Wait {
    /// Sessions to wait for; the first one to get there ends the wait
    #[arg(required = true)]
    ids: Vec<String>,
    /// How long to wait at most (`90s`, `10m`)
    #[arg(long = "for", value_name = tr("DURATION"), value_parser = parse_duration, default_value = "100s")]
    limit: Duration,
    #[arg(long, value_enum, default_value_t)]
    until: Until,
}

/// 這個 session 的 `--json`；`state_since` 跟 `created_at` 同一種寫法
pub fn summary(context: &Context, session: &Session, state: State) -> Value {
    let since = context.store.since(&session.id, state).and_then(|at| Timestamp::try_from(at).ok());
    json!({
        "id": session.id, "title": session.title, "state": state.name(),
        "state_since": since.map_or_else(|| session.created_at.clone(), |at| at.to_string()),
        "directory": session.directory, "worktree": worktree::containing(&session.directory),
        "created_at": session.created_at, "report_to": session.report_to,
    })
}

fn last_reply(context: &Context, session: &Session) -> String {
    let config = claude::config_directory(&context.local.home);
    transcripts::last_reply_of(&config, &session.directory, &session.id).unwrap_or_default()
}

fn with_reply(mut value: Value, reply: &str) -> Value {
    if let Some(fields) = value.as_object_mut() {
        fields.insert("last_reply".to_owned(), json!(reply));
    }
    value
}

fn cut(text: &str) -> String {
    let mut short: String = text.chars().take(REPLY_CHARS).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    short
}

fn check(names: &[String]) -> Outcome {
    let known = State::ALL.map(State::name);
    names.iter().find(|one| !known.contains(&one.as_str())).map_or(Ok(()), |bad| {
        Err(Problem::Refused(trf!("No such state: {bad} (available: {known})", bad, known = known.join(tr(", ")))))
    })
}

fn list(context: &Context, output: Output, list: List) -> Outcome {
    check(&list.state)?;
    let inside = list.dir.map(|dir| folder(Some(dir))).transpose()?;
    let inside = inside.map(|one| one.canonicalize().unwrap_or(one));
    let mut found = Vec::new();
    for one in context.store.list()? {
        if inside.as_deref().is_some_and(|dir: &Path| !one.directory.starts_with(dir)) {
            continue;
        }
        let state = context.store.state(&one.id)?;
        if list.state.is_empty() || list.state.iter().any(|name| name == state.name()) {
            found.push((one, state));
        }
    }
    let lines: Vec<String> =
        found.iter().map(|(one, state)| format!("{}  {}  {}", one.short_id(), state.label(), one.title)).collect();
    // 每個都要讀對話的結尾，只在要印的時候讀
    let value = output.wants_json().then(|| {
        found.iter().map(|(one, state)| with_reply(summary(context, one, *state), &cut(&last_reply(context, one))))
    });
    output.emit(&value.into_iter().flatten().collect(), &lines);
    Ok(())
}

fn wait(context: &Context, output: Output, wait: &Wait) -> Outcome {
    let all = wait.ids.iter().map(|id| context.store.find(id)).collect::<Outcome<Vec<_>>>()?;
    let Some((found, state)) = wait_for(context, &all, wait.until, wait.limit)? else {
        return Err(Problem::Refused(tr("Not there yet; run the same command again to keep waiting").to_owned()));
    };
    let reply = last_reply(context, &found);
    let mut lines = vec![format!("{}  {}  {}", found.short_id(), state.label(), found.title)];
    lines.extend((!reply.is_empty()).then(|| reply.clone()));
    output.emit(&with_reply(summary(context, &found, state), &reply), &lines);
    Ok(())
}
