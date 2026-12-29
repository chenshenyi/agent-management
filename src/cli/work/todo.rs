//! 資料夾的待辦命令。

use std::env;
use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::session::SESSION_ENV;
use crate::actions::{Context, todo};
use crate::cli::folder;
use crate::cli::output::Output;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_todo::{Item, Kind, View, outline, visible};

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
        /// Also the folders below this one, and the worktrees of repos in it
        #[arg(long)]
        below: bool,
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
        /// Also the folders below this one, and the worktrees of repos in it
        #[arg(long)]
        below: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

/// 每個資料夾一串；只列一個資料夾時不寫是哪個
fn print(output: Output, folders: &[(Option<PathBuf>, Vec<Item>)]) {
    let (mut lines, mut values) = (Vec::new(), Vec::new());
    for (directory, items) in folders.iter().filter(|(_, items)| !items.is_empty()) {
        lines.extend(directory.iter().map(|one| one.display().to_string()));
        for (depth, one) in outline(items) {
            let mark = if one.done { "x" } else { " " };
            let kind = if one.kind == Kind::Todo { String::new() } else { trf!(" ({kind})", kind = one.kind.label()) };
            lines.push(format!("{}  {}[{mark}]  {}{kind}", one.id, "  ".repeat(depth), one.text));
            let mut value = json!({
                "id": one.id, "text": one.text, "done": one.done, "created_at": one.created_at,
                "kind": one.kind.name(), "parent": one.parent, "depth": depth, "session": one.session,
            });
            if let (Some(directory), Some(fields)) = (directory, value.as_object_mut()) {
                fields.insert("directory".to_owned(), json!(directory));
            }
            values.push(value);
        }
    }
    output.emit(&Value::Array(values), &lines);
}

pub fn run(context: &Context, output: Output, action: Todo) -> Outcome {
    match action {
        Todo::List { kind: kinds, open, done, below, dir } => {
            let mut keys: Vec<String> = kinds.iter().map(|name| format!("kind:{name}")).collect();
            keys.extend(open.then(|| "open".to_owned()));
            keys.extend(done.then(|| "done".to_owned()));
            let keys = keys.iter().map(String::as_str);
            let directory = folder(dir)?;
            if below {
                let view = View::parse(keys).map_err(Problem::Refused)?;
                let folders = todo::below(context, &directory)?.into_iter();
                let shown = folders.map(|one| (Some(one.directory), visible(&one.items, &view)));
                print(output, &shown.collect::<Vec<_>>());
            } else {
                print(output, &[(None, todo::list_filtered(context, &directory, keys)?)]);
            }
        }
        Todo::Add { text, parent, kind, dir } => {
            let kind = Kind::parse(&kind).map_err(Problem::Refused)?;
            let session = env::var(SESSION_ENV).ok();
            let added = todo::add(context, &folder(dir)?, &text, kind, parent.as_deref(), session.as_deref())?;
            output.emit(&json!({ "id": added.id, "text": added.text }), &[format!("{}  {}", added.id, added.text)]);
        }
        Todo::Kind { id, kind, dir } => {
            todo::set_kind(context, &folder(dir)?, &id, Kind::parse(&kind).map_err(Problem::Refused)?)?;
        }
        Todo::Done { id, undo, dir } => todo::set_done(context, &folder(dir)?, &id, !undo)?,
        Todo::Rm { id, dir } => todo::remove(context, &folder(dir)?, &id)?,
        Todo::Clear { below, dir } => {
            let removed = todo::clear_done(context, &folder(dir)?, below)?;
            output.emit(
                &json!({ "removed": removed }),
                &[trn!(removed, "Removed {removed} item" | "Removed {removed} items")],
            );
        }
    }
    Ok(())
}
