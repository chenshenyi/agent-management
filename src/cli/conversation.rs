//! 一段對話的背景任務、context 用量、壓縮與匯出。

use std::fs;
use std::path::PathBuf;

use clap::Subcommand;
use jiff::Timestamp;
use serde_json::json;

use super::output::Output;
use super::work::session::{self, directory_or_current, sent};
use crate::actions::conversation::context::{Fill, amount, breakdown, category, compact, current};
use crate::actions::conversation::{allowed, export, plan, tasks};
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
    /// Show the plan that is waiting for you (from a session whose permission mode is `plan`)
    Plan {
        id: String,
        /// Have claude carry it out; the session leaves the plan mode
        #[arg(long)]
        approve: bool,
    },
    /// What agents may do in a folder without asking
    #[command(subcommand)]
    Allowed(Allowed),
    /// Write the whole conversation as markdown (your messages and the replies, no tool output)
    Export {
        id: String,
        /// Save it to this new file instead of printing it
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum Allowed {
    /// List the rules of all folders
    List,
    /// Add a rule, such as `Bash(npm install *)`; worktrees share the rules of their repo
    Add {
        rule: String,
        /// Folder, repo or worktree; the current folder when omitted
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Remove a rule
    Rm {
        rule: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

impl Talk {
    /// 屬於哪個 plugin；`None` 是核心命令
    pub const fn owner(&self) -> Option<&'static str> {
        match self {
            Self::Continue { .. }
            | Self::Stop { .. }
            | Self::Tasks { .. }
            | Self::Export { .. }
            | Self::Plan { .. }
            | Self::Allowed(_) => None,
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

fn rules(context: &Context, output: Output, action: Allowed) -> Outcome {
    match action {
        Allowed::List => {
            let folders = allowed::all(context)?.folders;
            let lines: Vec<String> = folders
                .iter()
                .flat_map(|(folder, rules)| rules.iter().map(move |rule| format!("{}  {rule}", folder.display())))
                .collect();
            output.emit(&json!(folders), &lines);
            Ok(())
        }
        Allowed::Add { rule, dir } => allowed::add(context, &directory_or_current(dir)?, &rule),
        // 資料夾不在了也要刪得掉，所以找不到時照使用者給的
        Allowed::Rm { rule, dir } => {
            let given = dir.unwrap_or_else(|| PathBuf::from("."));
            let folder = fs::canonicalize(&given).map_or(given, |full| allowed::folder(&full));
            allowed::remove(context, &folder, &rule)
        }
    }
}

fn show_plan(context: &Context, output: Output, id: &str) -> Outcome {
    let found = plan::waiting(context, id);
    let text = found.ok_or_else(|| Problem::Refused(tr("No plan is waiting for you").to_owned()))?;
    output.emit(&json!(text), &[text.trim_end().to_owned()]);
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
        Talk::Plan { id, approve: false } => return show_plan(context, output, &context.store.find(&id)?.id),
        Talk::Plan { id, approve: true } => {
            let session = context.store.find(&id)?;
            sent(output, &session.id, plan::approve(context, &session)?);
        }
        Talk::Allowed(action) => return rules(context, output, action),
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
