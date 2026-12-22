//! 資料夾的待辦命令。

use std::env;
use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::{Context, todo};
use crate::cli::output::Output;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_todo::{Kind, outline};

/// 待辦是跟著資料夾（repo、worktree 各自一份）；`--dir` 省略時用目前的資料夾
#[derive(Debug, Subcommand)]
pub enum Todo {
    /// List to-dos
    List {
        /// Only this type (repeatable, any of them matches): todo, decision, review, running
        #[arg(long)]
        kind: Vec<String>,
        /// Only the unfinished ones
        #[arg(long, conflicts_with = "done")]
        open: bool,
        /// Only the finished ones
        #[arg(long)]
        done: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Add one
    Add {
        text: String,
        /// Put it under this one (id)
        #[arg(long)]
        parent: Option<String>,
        /// todo, decision (needs your decision), review (waiting for code review), running (AI is working on it)
        #[arg(long, default_value = "todo")]
        kind: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Mark as done (`--undo` marks it unfinished again); the start of the id is enough
    Done {
        id: String,
        #[arg(long)]
        undo: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Change the type: todo, decision, review, running
    Kind {
        id: String,
        kind: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Remove one; its children move up
    Rm {
        id: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Remove all finished ones
    Clear {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn directory(dir: Option<PathBuf>) -> Outcome<PathBuf> {
    dir.map_or_else(
        || {
            env::current_dir()
                .map_err(|error| Problem::Fatal(trf!("Could not read the current folder: {error}", error)))
        },
        Ok,
    )
}

pub fn run(context: &Context, output: Output, action: Todo) -> Outcome {
    match action {
        Todo::List { kind: kinds, open, done, dir } => {
            let mut keys: Vec<String> = kinds.iter().map(|name| format!("kind:{name}")).collect();
            keys.extend(open.then(|| "open".to_owned()));
            keys.extend(done.then(|| "done".to_owned()));
            let items = todo::list_filtered(context, &directory(dir)?, keys.iter().map(String::as_str))?;
            let ordered = outline(&items);
            let lines: Vec<String> = ordered
                .iter()
                .map(|(depth, one)| {
                    let mark = if one.done { "x" } else { " " };
                    let kind =
                        if one.kind == Kind::Todo { String::new() } else { trf!(" ({kind})", kind = one.kind.label()) };
                    format!("{}  {}[{mark}]  {}{kind}", one.id, "  ".repeat(*depth), one.text)
                })
                .collect();
            let value = ordered
                .iter()
                .map(|(depth, one)| {
                    json!({
                        "id": one.id, "text": one.text, "done": one.done, "created_at": one.created_at,
                        "kind": one.kind.name(), "parent": one.parent, "depth": depth,
                    })
                })
                .collect();
            output.emit(&Value::Array(value), &lines);
        }
        Todo::Add { text, parent, kind, dir } => {
            let kind = Kind::parse(&kind).map_err(Problem::Refused)?;
            let added = todo::add(context, &directory(dir)?, &text, kind, parent.as_deref())?;
            output.emit(&json!({ "id": added.id, "text": added.text }), &[format!("{}  {}", added.id, added.text)]);
        }
        Todo::Kind { id, kind, dir } => {
            todo::set_kind(context, &directory(dir)?, &id, Kind::parse(&kind).map_err(Problem::Refused)?)?;
        }
        Todo::Done { id, undo, dir } => todo::set_done(context, &directory(dir)?, &id, !undo)?,
        Todo::Rm { id, dir } => todo::remove(context, &directory(dir)?, &id)?,
        Todo::Clear { dir } => {
            let removed = todo::clear_done(context, &directory(dir)?)?;
            output.emit(
                &json!({ "removed": removed }),
                &[trn!(removed, "Removed {removed} item" | "Removed {removed} items")],
            );
        }
    }
    Ok(())
}
