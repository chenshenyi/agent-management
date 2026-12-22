//! `comment`：看改動時逐行寫下的意見。

use std::env;
use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::inspect::Target;
use crate::actions::{Context, remark};
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};

/// 意見跟著 repo（每個 worktree 各自一份）；`--dir` 省略時用目前的資料夾
#[derive(Debug, Subcommand)]
pub enum Comment {
    /// List the comments on lines of code
    List {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Write one on a line or a range (12 or 12-14)
    Add {
        file: PathBuf,
        lines: String,
        text: String,
        /// The lines were removed: take them from the last commit
        #[arg(long)]
        removed: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Change the text; it has to be sent again
    Edit {
        id: String,
        text: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Mark as resolved (`--undo` takes the mark off)
    Resolve {
        id: String,
        #[arg(long)]
        undo: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Send the ones that are not sent yet (or only these) to a session in one message
    Send {
        ids: Vec<String>,
        /// Session to send to; the top one of the folder when omitted
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Put them in Approvals as review comments on the open MR of this branch; nothing is posted before you approve
    Review {
        ids: Vec<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Remove one
    Rm {
        id: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Remove the resolved ones
    Clear {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn open(dir: Option<PathBuf>) -> Outcome<Target> {
    let current = || {
        env::current_dir().map_err(|error| Problem::Fatal(trf!("Could not read the current folder: {error}", error)))
    };
    Target::open(&dir.map_or_else(current, Ok)?)
}

fn range(text: &str) -> Outcome<(usize, usize)> {
    let (first, last) = text.split_once('-').unwrap_or((text, text));
    first
        .parse()
        .ok()
        .zip(last.parse().ok())
        .ok_or_else(|| Problem::Refused(trf!("“{text}” is not a line or a range such as 12-14", text)))
}

fn list(context: &Context, output: Output, target: &Target) -> Outcome {
    let found = remark::list(context, target)?;
    let value: Vec<Value> = found
        .iter()
        .map(|one| {
            json!({ "id": one.id, "path": one.place.path, "line": one.place.line, "last": one.place.last(),
                    "removed": one.place.removed, "code": one.place.code, "body": one.body, "state": one.state })
        })
        .collect();
    let lines: Vec<String> = found
        .iter()
        .map(|one| format!("{}  {:<8}  {}  {}", one.id, one.state.label(), one.place.label(), one.body))
        .collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

fn told(output: Output, message: String) {
    output.emit(&json!({ "message": message }), &[message]);
}

pub fn run(context: &Context, output: Output, action: Comment) -> Outcome {
    match action {
        Comment::List { dir } => list(context, output, &open(dir)?)?,
        Comment::Add { file, lines, text, removed, dir } => {
            let target = open(dir)?;
            // 整個檔案都被刪掉時不在磁碟上，路徑照給的用
            let path = if removed { file.to_string_lossy().into_owned() } else { remark::relative(&target, &file)? };
            let place = remark::place(&target, &path, range(&lines)?, removed)?;
            let added = remark::add(context, &target, place, &text)?;
            output.emit(&json!({ "id": added.id }), &[added.id]);
        }
        Comment::Edit { id, text, dir } => remark::edit(context, &open(dir)?, &id, &text)?,
        Comment::Resolve { id, undo, dir } => remark::resolve(context, &open(dir)?, &id, !undo)?,
        Comment::Send { ids, session, dir } => {
            told(output, remark::send(context, &open(dir)?, &ids, session.as_deref())?);
        }
        Comment::Review { ids, dir } => {
            let count = remark::review(context, &open(dir)?, &ids)?;
            told(output, trn!(count = count, "Put {count} comment in Approvals" | "Put {count} comments in Approvals"));
        }
        Comment::Rm { id, dir } => remark::remove(context, &open(dir)?, &id)?,
        Comment::Clear { dir } => {
            let count = remark::clear(context, &open(dir)?)?;
            let message = if count == 0 {
                tr("There is nothing resolved to remove").to_owned()
            } else {
                trn!(count = count, "Removed {count} comment" | "Removed {count} comments")
            };
            told(output, message);
        }
    }
    Ok(())
}
