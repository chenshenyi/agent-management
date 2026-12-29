//! 資料夾的待辦命令。

use std::env;
use std::path::PathBuf;
use std::slice;

use clap::{Args, Subcommand};
use serde_json::{Value, json};

use crate::actions::session::SESSION_ENV;
use crate::actions::{self, Context, todo};
use crate::cli::folder;
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_todo::{Change, Item, Kind, Owner, Step, View, Waits, outline, visible};

/// 等誰、等什麼、誰才能做；`add` 與 `set` 共用
#[derive(Debug, Args)]
pub struct Waiting {
    /// Who it is waiting for: user, others (for example a review), system (a build, a pipeline); none stops waiting
    #[arg(long, value_name = "WHO")]
    wait: Option<String>,
    /// What it is waiting for; it stops waiting once every approval card whose id is in it has been answered
    #[arg(long)]
    what: Option<String>,
    /// Web address where the progress can be seen
    #[arg(long)]
    link: Option<String>,
    /// Who does it: agent, or user when only the user can
    #[arg(long, value_name = "WHO")]
    owner: Option<String>,
}

impl Waiting {
    fn change(self) -> Outcome<Change> {
        let wait = match self.wait.as_deref() {
            None => Step::Keep,
            Some("none") => Step::Clear,
            Some(name) => Step::For(Waits::parse(name).map_err(Problem::Refused)?),
        };
        let owner = self.owner.as_deref().map(Owner::parse).transpose().map_err(Problem::Refused)?;
        Ok(Change { wait, what: self.what, link: self.link, owner })
    }
}

/// 待辦是跟著資料夾（repo、worktree 各自一份）；`--dir` 省略時用目前的資料夾
#[derive(Debug, Subcommand)]
pub enum Todo {
    /// List to-dos
    List {
        /// Only this type (repeatable, any of them matches): todo, decision, review, running
        #[arg(long)]
        kind: Vec<String>,
        /// Only what is waiting for this one (repeatable, any of them matches): user, others, system
        #[arg(long, value_name = "WHO")]
        waiting: Vec<String>,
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
        #[command(flatten)]
        waits: Waiting,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Mark as done (`--undo` marks it unfinished again); the start of the id is enough
    Done {
        id: String,
        #[arg(long)]
        undo: bool,
        /// Tell the session that wrote it that you have done it, so that it goes on (only you, not an agent)
        #[arg(long, conflicts_with = "undo")]
        tell: bool,
        /// With --tell, start a new session when the one that wrote it is gone
        #[arg(long, requires = "tell")]
        new_session: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Change what it is waiting for and who does it
    Set {
        id: String,
        #[command(flatten)]
        waits: Waiting,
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
            let reason = one.waiting().map_or_default(|waits| {
                let what = one.wait.as_ref().map_or("", |wait| wait.what.as_str());
                let colon = if what.is_empty() { "" } else { ": " };
                format!(" [{}{colon}{what}]", waits.label())
            });
            lines.push(format!("{}  {}[{mark}]  {}{kind}{reason}", one.id, "  ".repeat(depth), one.text));
            let mut value = json!({
                "id": one.id, "text": one.text, "done": one.done, "created_at": one.created_at,
                "kind": one.kind.name(), "parent": one.parent, "depth": depth, "session": one.session,
                "waiting": one.waiting().map(Waits::name), "owner": one.owner.name(),
                "wait": one.wait.as_ref().map(|wait| json!({
                    "kind": wait.kind.name(), "what": wait.what, "link": wait.link,
                })),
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
        Todo::List { kind: kinds, waiting, open, done, below, dir } => {
            let mut keys: Vec<String> = kinds.iter().map(|name| format!("kind:{name}")).collect();
            keys.extend(waiting.iter().map(|name| format!("waiting:{name}")));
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
        Todo::Add { text, parent, kind, waits, dir } => {
            let kind = Kind::parse(&kind).map_err(Problem::Refused)?;
            let session = env::var(SESSION_ENV).ok();
            let added = todo::add(
                context,
                &folder(dir)?,
                todo::New {
                    text: &text,
                    kind,
                    parent: parent.as_deref(),
                    session: session.as_deref(),
                    change: waits.change()?,
                },
            )?;
            output.emit(&json!({ "id": added.id, "text": added.text }), &[format!("{}  {}", added.id, added.text)]);
        }
        Todo::Kind { id, kind, dir } => {
            todo::set_kind(context, &folder(dir)?, &id, Kind::parse(&kind).map_err(Problem::Refused)?)?;
        }
        Todo::Set { id, waits, dir } => todo::set(context, &folder(dir)?, &id, waits.change()?)?,
        Todo::Done { id, tell: true, new_session, dir, .. } => {
            actions::only_user(tr("Only the user can say that they have done it; leave out --tell"))?;
            let told = todo::done_tell(context, &folder(dir)?, &id, new_session)?;
            output.emit(&json!({ "told": told }), slice::from_ref(&told));
        }
        Todo::Done { id, undo, dir, .. } => todo::set_done(context, &folder(dir)?, &id, !undo)?,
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
