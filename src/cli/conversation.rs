//! 一段對話的背景任務、context 用量、壓縮與匯出。

use std::path::PathBuf;

use clap::Subcommand;
use jiff::Timestamp;
use serde_json::json;

use super::output::Output;
use super::work::session::{self, sent};
use crate::actions::conversation::context::{Fill, amount, breakdown, category, compact, current};
use crate::actions::conversation::{export, tasks};
use crate::actions::{Context, usage};
use am_chat::activity::Kind;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

#[derive(Debug, Subcommand)]
pub enum Talk {
    /// Pick up a turn that was cut off (stopped, or its terminal was closed), in the background
    Continue { id: String },
    /// Stop a background run, or end the terminal it is open in, so you can go on here
    Stop { id: String },
    /// Commands and subagents a background run still has going in the background
    Tasks { id: String },
    /// How much of its context a conversation uses
    Context {
        id: String,
        /// Ask Claude Code what takes up the space (starts claude, but does not call the model)
        #[arg(long)]
        details: bool,
    },
    /// Have claude replace the conversation so far with a summary, so that later turns use less quota (this uses quota once)
    Compact {
        id: String,
        /// What the summary has to keep
        keep: Option<String>,
    },
    /// Write the whole conversation as markdown (your messages and the replies, no tool output)
    Export {
        id: String,
        /// Save it to this new file instead of printing it
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

impl Talk {
    /// 屬於哪個 plugin；`None` 是核心命令
    pub const fn owner(&self) -> Option<&'static str> {
        match self {
            Self::Continue { .. } | Self::Stop { .. } | Self::Tasks { .. } | Self::Export { .. } => None,
            Self::Context { .. } | Self::Compact { .. } => Some("context"),
        }
    }
}

fn show_tasks(context: &Context, output: Output, id: &str) {
    let now = Timestamp::now().as_second();
    let name = |kind| match kind {
        Kind::Command => "command",
        Kind::Agent => "agent",
    };
    let found = tasks(context, id);
    let value = found
        .iter()
        .map(|one| {
            json!({ "id": one.id, "kind": name(one.kind), "description": one.description, "doing": one.doing, "started": one.started })
        })
        .collect::<Vec<_>>();
    let lines: Vec<String> = found
        .iter()
        .map(|one| {
            let running = usage::span(now.saturating_sub(one.started));
            format!("{}  {running}  {}  {}", name(one.kind), one.description, one.doing).trim_end().to_owned()
        })
        .collect();
    output.emit(&json!(value), &lines);
}

fn show_context(context: &Context, output: Output, id: &str, details: bool) -> Outcome {
    let session = context.store.find(id)?;
    if details {
        let found = breakdown(context, &session)?;
        let rows: Vec<_> =
            found.categories.iter().map(|one| json!({ "name": one.name, "tokens": one.tokens })).collect();
        let lines = found.categories.iter().map(|one| format!("{}  {}", amount(one.tokens), category(&one.name)));
        let total = Fill { used: found.used, window: Some(found.window) }.label();
        output.emit(
            &json!({ "model": found.model, "used": found.used, "window": found.window, "categories": rows }),
            &lines.chain([total]).collect::<Vec<_>>(),
        );
        return Ok(());
    }
    let fill = current(context, &session.id)
        .ok_or_else(|| Problem::Refused(tr("This session has no conversation yet").to_owned()))?;
    let value = json!({ "used": fill.used, "window": fill.window, "percent": fill.percent() });
    output.emit(&value, &[fill.label()]);
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Talk) -> Outcome {
    match action {
        Talk::Continue { id } => return session::carry_on(context, output, &id),
        Talk::Stop { id } => return session::stop(context, &id),
        Talk::Tasks { id } => show_tasks(context, output, &context.store.find(&id)?.id),
        Talk::Context { id, details } => return show_context(context, output, &id, details),
        Talk::Compact { id, keep } => {
            let session = context.store.find(&id)?;
            let launch = compact(context, &session, &keep.unwrap_or_default())?;
            sent(output, &session.id, launch);
        }
        Talk::Export { id, output: None } => {
            let text = export::text(context, &context.store.find(&id)?)?;
            output.emit(&json!(text), &[text.trim_end().to_owned()]);
        }
        Talk::Export { id, output: Some(path) } => {
            let saved = export::save(context, &context.store.find(&id)?, &path, false)?;
            output.emit(&json!(saved), &[saved.display().to_string()]);
        }
    }
    Ok(())
}
