//! 一段對話的背景任務、context 用量、壓縮、計畫、目標、旁問、分支、還原與匯出。

use std::fs;
use std::path::PathBuf;

use clap::Subcommand;
use jiff::Timestamp;
use serde_json::{Value, json};

use super::folder;
use super::output::Output;
use super::work::session::{self, sent};
use crate::actions::conversation::context::{Fill, amount, breakdown, category, compact, current};
use crate::actions::conversation::{allowed, aside, branch, export, goal, plan, restore, task, tasks};
use crate::actions::{Context, main_folder, snapshot, usage};
use crate::model::session::Session;
use am_chat::activity::Kind;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::time::ago;
use am_core::trf;
use am_git::restore::Kind as Change;

#[derive(Debug, Subcommand)]
pub enum Talk {
    /// Pick up a turn that was cut off (stopped, or its terminal was closed), in the background
    Continue { id: String },
    /// Stop a background run, or end the terminal it is open in, so you can go on here
    Stop { id: String },
    /// Commands and subagents a background run still has going in the background
    Tasks {
        id: String,
        /// Show what this one was told to do and its output or latest reply so far (its id is in the list); also after it ended, until the next run
        task: Option<String>,
    },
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
    /// Show the goal of a session, or set one: claude keeps working until the condition is true (this uses quota)
    Goal {
        id: String,
        /// What has to be true when the work is done, such as `all tests pass`
        condition: Option<String>,
        /// Send this message first
        #[arg(long, requires = "condition")]
        message: Option<String>,
        /// Drop the goal; a run in progress is stopped
        #[arg(long, conflicts_with_all = ["condition", "message"])]
        clear: bool,
    },
    /// Ask something on the side: the answer is not added to the conversation and a run in progress goes on (this uses quota once)
    Aside { id: String, question: String },
    /// Copy the whole conversation into a new session; the original stays as it is
    Branch {
        id: String,
        #[arg(long)]
        title: Option<String>,
        /// Let the new session work in a new worktree on this branch
        #[arg(long, value_name = "BRANCH")]
        worktree: Option<String>,
        /// Also copy the uncommitted changes (staged and untracked files too, not ignored ones) into the new worktree
        #[arg(long, requires = "worktree")]
        with_changes: bool,
    },
    /// List the snapshots taken before each message of a session and what that turn changed (changed ones come with a commit for `show <hash>`)
    Snapshots { id: String },
    /// Put the files back to how they were before a message was sent; the conversation, the branch and the index stay. Without `--apply`, only list what would change
    Restore {
        id: String,
        /// Which snapshot (`number` in `snapshots`)
        number: usize,
        /// Do it; a snapshot of the files as they are now is saved first
        #[arg(long)]
        apply: bool,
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
            Self::Continue { .. } | Self::Stop { .. } | Self::Plan { .. } => None,
            Self::Tasks { .. } => Some("tasks"),
            Self::Export { .. } => Some("export"),
            Self::Branch { .. } => Some("branch"),
            Self::Allowed(_) => Some("allowed"),
            Self::Context { .. } | Self::Compact { .. } => Some("context"),
            Self::Goal { .. } => Some("goal"),
            Self::Aside { .. } => Some("aside"),
            Self::Snapshots { .. } | Self::Restore { .. } => Some("snapshots"),
        }
    }
}

const fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Command => "command",
        Kind::Agent => "agent",
    }
}

fn show_task(context: &Context, output: Output, id: &str, wanted: &str) -> Outcome {
    let found = task::look(context, id, wanted)?;
    let trace = &found.trace;
    let value = json!({
        "id": wanted, "kind": kind_name(trace.kind), "description": trace.description, "state": found.state(),
        "doing": trace.doing, "instructions": trace.instructions,
        "content": found.content.as_ref().map(|one| &one.text), "cut": found.content.as_ref().is_some_and(|one| one.cut),
    });
    let mut lines = vec![format!("{}  {}", trace.description, found.progress())];
    for section in found.sections() {
        lines.push(format!("\n{}", section.title));
        lines.extend(section.note.map(|note| format!("({note})")));
        lines.extend((!section.text.is_empty()).then_some(section.text));
    }
    output.emit(&value, &lines);
    Ok(())
}

fn show_tasks(context: &Context, output: Output, id: &str) {
    let now = Timestamp::now().as_second();
    let found = tasks(context, id);
    let value = found
        .iter()
        .map(|one| {
            json!({ "id": one.id, "kind": kind_name(one.kind), "description": one.description, "doing": one.doing, "started": one.started })
        })
        .collect::<Vec<_>>();
    let lines: Vec<String> = found
        .iter()
        .map(|one| {
            let running = usage::span(now.saturating_sub(one.started));
            format!("{}  {}  {running}  {}  {}", one.id, kind_name(one.kind), one.description, one.doing)
                .trim_end()
                .to_owned()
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
        Allowed::Add { rule, dir } => allowed::add(context, &folder(dir)?, &rule),
        // 資料夾不在了也要刪得掉，所以找不到時照使用者給的
        Allowed::Rm { rule, dir } => {
            let given = dir.unwrap_or_else(|| PathBuf::from("."));
            let folder = fs::canonicalize(&given).map_or(given, |full| main_folder(&full));
            allowed::remove(context, &folder, &rule)
        }
    }
}

fn show_plan(context: &Context, output: Output, id: &str) -> Outcome {
    let found = plan::waiting(context, id, context.store.state(id)?);
    let text = found.ok_or_else(|| Problem::Refused(tr("No plan is waiting for you").to_owned()))?;
    output.emit(&json!(text), &[text.trim_end().to_owned()]);
    Ok(())
}

fn show_goal(context: &Context, output: Output, id: &str) {
    let found = goal::current(context, id);
    let line = found.as_ref().map_or_else(
        || tr("This session has no goal").to_owned(),
        |one| format!("{}\n{}", one.condition, goal::progress(one)),
    );
    let value = found
        .map(|one| json!({ "condition": one.condition, "rounds": one.rounds, "met": one.met, "reason": one.reason }));
    output.emit(&json!(value), &[line]);
}

fn split_off(
    context: &Context,
    output: Output,
    session: &Session,
    title: &str,
    (branch, carry): (Option<&str>, bool),
) -> Outcome {
    let made = branch::create(context, session, title, branch, carry)?;
    let directory = made.session.directory.display().to_string();
    let value = json!({ "id": made.session.id, "title": made.session.title, "directory": directory });
    let first = format!("{}  {}  {directory}", made.session.short_id(), made.session.title);
    output.emit(&value, &[vec![first], made.notes].concat());
    Ok(())
}

fn snapshots(context: &Context, output: Output, id: &str) -> Outcome {
    let turns = snapshot::turns(context, &context.store.find(id)?)?;
    let value = turns
        .iter()
        .map(|turn| json!({ "number": turn.number, "changes": turn.changes, "title": turn.commit.subject, "message": turn.commit.message, "at": turn.commit.at, "when": ago(turn.commit.at) }))
        .collect();
    let lines: Vec<String> = turns
        .iter()
        .map(|turn| {
            let mark = turn
                .changes
                .as_deref()
                .map_or_else(|| tr("(no changes)").to_owned(), |hash| hash.chars().take(7).collect());
            format!("{}  {mark}  {}  {}", turn.number, ago(turn.commit.at), turn.commit.subject)
        })
        .collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

/// 不帶 `apply` 只列出會變的檔案
fn restore(context: &Context, output: Output, id: &str, number: usize, apply: bool) -> Outcome {
    let session = context.store.find(id)?;
    let found = restore::preview(context, &session, number)?;
    if apply {
        restore::apply(context, &session, number, &found.current)?;
    }
    let name = |kind: Change| match kind {
        Change::Returned => "returned",
        Change::Changed => "changed",
        Change::Deleted => "deleted",
    };
    let files: Vec<_> = found.files.iter().map(|(kind, path)| json!({ "path": path, "change": name(*kind) })).collect();
    let note = if apply { tr("Restored") } else { tr("Nothing has changed yet; add --apply to restore") };
    let lines = [vec![trf!("Before “{title}”", title = found.title)], found.lines(), vec![note.to_owned()]].concat();
    output.emit(&json!({ "title": found.title, "files": files, "restored": apply }), &lines);
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Talk) -> Outcome {
    match action {
        Talk::Continue { id } => return session::carry_on(context, output, &id),
        Talk::Stop { id } => return session::stop(context, &id),
        Talk::Snapshots { id } => return snapshots(context, output, &id),
        Talk::Restore { id, number, apply } => return restore(context, output, &id, number, apply),
        Talk::Tasks { id, task: Some(task) } => {
            return show_task(context, output, &context.store.find(&id)?.id, &task);
        }
        Talk::Tasks { id, task: None } => show_tasks(context, output, &context.store.find(&id)?.id),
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
        Talk::Goal { id, clear: true, .. } => return goal::clear(context, &context.store.find(&id)?),
        Talk::Goal { id, condition: None, .. } => show_goal(context, output, &context.store.find(&id)?.id),
        Talk::Goal { id, condition: Some(condition), message, .. } => {
            let session = context.store.find(&id)?;
            let launch = goal::set(context, &session, &condition, &message.unwrap_or_default(), &[])?;
            sent(output, &session.id, launch);
        }
        Talk::Aside { id, question } => {
            let answer = aside::ask(context, &context.store.find(&id)?, &question)?;
            output.emit(&json!(answer), &[answer.trim_end().to_owned()]);
        }
        Talk::Branch { id, title, worktree, with_changes } => {
            let session = context.store.find(&id)?;
            let wanted = (worktree.as_deref(), with_changes);
            return split_off(context, output, &session, &title.unwrap_or_default(), wanted);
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
