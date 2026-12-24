//! `comment`：看改動時逐行寫下的意見。

use std::env;
use std::path::PathBuf;

use clap::{Args, Subcommand};
use serde_json::{Value, json};

use crate::actions::inspect::Target;
use crate::actions::remark::Origin;
use crate::actions::remark::ai::{self, Level, Order};
use crate::actions::remote::review;
use crate::actions::{Context, remark};
use crate::cli::output::Output;
use crate::model::remark::Topic;
use crate::system::clock::clock;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};

/// 哪裡的意見：資料夾，或在那裡打開的 MR
#[derive(Debug, Args)]
pub struct Whose {
    /// Comments on this MR (number or address) instead of the files; open it with `review open` first
    #[arg(long, value_name = "NUMBER")]
    mr: Option<String>,
    #[arg(long)]
    dir: Option<PathBuf>,
}

impl Whose {
    fn origin(self, context: &Context) -> Outcome<Origin> {
        let target = open(self.dir)?;
        let version = self.mr.map(|which| review::find(context, &target, &which)).transpose()?;
        let version = version.map(|(key, one)| one.version(&key));
        Ok(Origin { target, version })
    }
}

/// 意見跟著 repo（每個 worktree 各自一份）；`--dir` 省略時用目前的資料夾
#[derive(Debug, Subcommand)]
pub enum Comment {
    /// List the comments on lines of code
    List {
        #[command(flatten)]
        whose: Whose,
    },
    /// Write one on a line or a range (12 or 12-14)
    Add {
        file: PathBuf,
        lines: String,
        text: String,
        /// The lines were removed: take them from the last commit
        #[arg(long)]
        removed: bool,
        #[command(flatten)]
        whose: Whose,
    },
    /// Change the text; it has to be sent again
    Edit {
        id: String,
        text: String,
        #[command(flatten)]
        whose: Whose,
    },
    /// Mark as resolved (`--undo` takes the mark off)
    Resolve {
        id: String,
        #[arg(long)]
        undo: bool,
        #[command(flatten)]
        whose: Whose,
    },
    /// Send the ones that are not sent yet (or only these) to a session in one message
    Send {
        ids: Vec<String>,
        /// Session to send to; the top one of the folder when omitted
        #[arg(long)]
        session: Option<String>,
        #[command(flatten)]
        whose: Whose,
    },
    /// Put them in Approvals as one review of the open MR of this branch; nothing is posted before you approve
    Review {
        ids: Vec<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Keep what the AI suggested (or only these), so that it can be sent
    Accept {
        ids: Vec<String>,
        #[command(flatten)]
        whose: Whose,
    },
    /// Throw away what the AI suggested (or only these)
    Dismiss {
        ids: Vec<String>,
        #[command(flatten)]
        whose: Whose,
    },
    /// Let the AI review the changes; what it finds becomes suggested comments (uses quota)
    #[command(subcommand)]
    Ai(Ai),
    /// Remove one
    Rm {
        id: String,
        #[command(flatten)]
        whose: Whose,
    },
    /// Remove the resolved ones
    Clear {
        #[command(flatten)]
        whose: Whose,
    },
}

#[derive(Debug, Args)]
pub struct Ask {
    #[arg(value_enum)]
    topic: Topic,
    /// How thorough; higher uses more quota
    #[arg(long, value_enum, default_value_t)]
    level: Level,
    /// Review what the MR of this branch changes, given the branch it merges into.
    /// When omitted: the changes that are not committed, or the whole branch when there are none
    #[arg(long, value_name = "BRANCH")]
    base: Option<String>,
    #[arg(long)]
    dir: Option<PathBuf>,
}

/// 請 AI review；找到的是「建議」，留下之後才送得出去
#[derive(Debug, Subcommand)]
pub enum Ai {
    /// Start in the background and return
    Start(Ask),
    /// Run here and wait for the result
    Run(Ask),
    /// Stop the one that is running
    Stop {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Show the state of the latest one and what it said
    Status {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

pub fn open(dir: Option<PathBuf>) -> Outcome<Target> {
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

fn list(context: &Context, output: Output, origin: &Origin) -> Outcome {
    let found = remark::list(context, origin)?;
    let value: Vec<Value> = found
        .iter()
        .map(|one| {
            json!({ "id": one.id, "path": one.place.path, "line": one.place.line, "last": one.place.last(),
                    "removed": one.place.removed, "code": one.place.code, "body": one.body, "state": one.state, "topic": one.topic })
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

fn ai_review(context: &Context, output: Output, action: Ai) -> Outcome {
    let order = |ask: Ask| -> Outcome<(Target, Order)> {
        Ok((open(ask.dir)?, Order { topic: ask.topic, level: ask.level, base: ask.base }))
    };
    match action {
        Ai::Start(ask) => {
            let (target, order) = order(ask)?;
            ai::start(context, &target, &order)?;
            told(output, tr("The AI is reviewing in the background").to_owned());
        }
        Ai::Run(ask) => {
            let (target, order) = order(ask)?;
            let lines = ai::run(context, &target, &order)?;
            output.emit(&json!({ "message": lines.join("\n") }), &lines);
        }
        Ai::Stop { dir } => ai::stop(context, &open(dir)?)?,
        Ai::Status { dir } => {
            let Some((run, said)) = ai::latest(context, &open(dir)?) else {
                output.emit(&Value::Null, &[tr("There has not been an AI review here").to_owned()]);
                return Ok(());
            };
            let value = json!({ "state": run.state.name(), "started": run.started, "message": said.join("\n") });
            let mut lines = vec![format!("{}  {}", clock(run.started), run.state.label())];
            lines.extend(said);
            output.emit(&value, &lines);
        }
    }
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Comment) -> Outcome {
    match action {
        Comment::List { whose } => list(context, output, &whose.origin(context)?)?,
        Comment::Add { file, lines, text, removed, whose } => {
            let origin = whose.origin(context)?;
            // 整個檔案都被刪掉時、看 MR 時不一定在磁碟上，路徑照給的用
            let path = if removed || origin.version.is_some() {
                file.to_string_lossy().into_owned()
            } else {
                remark::relative(&origin.target, &file)?
            };
            let place = remark::place(&origin, &path, range(&lines)?, removed)?;
            let added = remark::add(context, &origin, place, &text)?;
            output.emit(&json!({ "id": added.id }), &[added.id]);
        }
        Comment::Edit { id, text, whose } => remark::edit(context, &whose.origin(context)?, &id, &text)?,
        Comment::Resolve { id, undo, whose } => remark::resolve(context, &whose.origin(context)?, &id, !undo)?,
        Comment::Send { ids, session, whose } => {
            told(output, remark::send(context, &whose.origin(context)?, &ids, session.as_deref())?);
        }
        Comment::Review { ids, dir } => {
            let count = remark::review(context, &open(dir)?, &ids)?;
            told(output, trn!(count = count, "Put {count} comment in Approvals" | "Put {count} comments in Approvals"));
        }
        Comment::Accept { ids, whose } => {
            let count = remark::accept(context, &whose.origin(context)?, &ids)?;
            told(output, trn!(count = count, "Kept {count} suggestion" | "Kept {count} suggestions"));
        }
        Comment::Dismiss { ids, whose } => {
            let count = remark::dismiss(context, &whose.origin(context)?, &ids)?;
            told(output, trn!(count = count, "Dismissed {count} suggestion" | "Dismissed {count} suggestions"));
        }
        Comment::Ai(action) => ai_review(context, output, action)?,
        Comment::Rm { id, whose } => remark::remove(context, &whose.origin(context)?, &id)?,
        Comment::Clear { whose } => {
            let count = remark::clear(context, &whose.origin(context)?)?;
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
