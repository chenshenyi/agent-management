//! 里程碑的命令，跟右側欄的里程碑分頁同一份資料。改網站的只提出核可卡片：agent 也能跑這些命令。

use std::env;
use std::path::PathBuf;

use clap::Subcommand;
use serde_json::json;

use super::listing::{Place, proposed};
use crate::actions::Context;
use crate::actions::remote::tracker::{self, Change};
use crate::actions::session::SESSION_ENV;
use crate::cli::output::Output;
use crate::cli::work::approval::body;
use am_core::problem::{Outcome, Problem};
use am_forge::Forge;
use am_forge::tracker::milestone::{self, Item, Milestone as Found};

#[derive(Debug, Subcommand)]
pub enum Milestone {
    /// Milestones of the repo, with their due date and progress
    List {
        /// The closed ones
        #[arg(long)]
        closed: bool,
        #[command(flatten)]
        place: Place,
    },
    /// Issues and MRs of a milestone
    View {
        /// `number` in `milestone list --json`
        number: u64,
        #[command(flatten)]
        place: Place,
    },
    /// Propose a new milestone; it is created only after the user approves it in Approvals
    Create {
        #[arg(long)]
        title: String,
        /// Description (markdown)
        #[arg(long, default_value = "")]
        body: String,
        /// Read the description from a file; `-` is stdin
        #[arg(long, conflicts_with = "body")]
        body_file: Option<PathBuf>,
        /// Due date, as YYYY-MM-DD
        #[arg(long, default_value = "")]
        due: String,
        #[command(flatten)]
        place: Place,
    },
    /// Propose closing a milestone; it is closed only after the user approves it in Approvals
    Close {
        number: u64,
        #[command(flatten)]
        place: Place,
    },
    /// Propose reopening a milestone; it is reopened only after the user approves it in Approvals
    Reopen {
        number: u64,
        #[command(flatten)]
        place: Place,
    },
}

impl Milestone {
    /// 會改網站的：只提出核可卡片
    pub const fn proposes(&self) -> bool {
        matches!(self, Self::Create { .. } | Self::Close { .. } | Self::Reopen { .. })
    }
}

fn row(one: &Found) -> String {
    let progress = one.progress.map_or_default(|(closed, all)| format!("{closed}/{all}"));
    format!("  {} {}  {}  {progress}  {}", one.number, one.title, one.due, one.url)
}

fn item(one: &Item) -> String {
    let sigil = if one.request { "!" } else { "#" };
    format!("  {sigil}{} {}  {}", one.number, one.title, one.url)
}

/// 提出一張卡片
fn propose(context: &Context, output: Output, (top, forge): (PathBuf, Forge), change: Change) -> Outcome {
    let session = env::var(SESSION_ENV).ok();
    let card = tracker::propose(context, &top, forge, change, session.as_deref())?;
    proposed(output, &card);
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Milestone) -> Outcome {
    let named = |top: &PathBuf, forge, number| milestone::one(top, forge, number).map_err(Problem::Refused);
    match action {
        Milestone::List { closed, place } => {
            let (top, forge) = place.open(context)?;
            let found = milestone::list(&top, forge, !closed).map_err(Problem::Refused)?;
            output.emit(&json!(found), &found.iter().map(row).collect::<Vec<_>>());
            Ok(())
        }
        Milestone::View { number, place } => {
            let (top, forge) = place.open(context)?;
            let found = milestone::items(&top, forge, number).map_err(Problem::Refused)?;
            output.emit(&json!(found), &found.iter().map(item).collect::<Vec<_>>());
            Ok(())
        }
        Milestone::Create { title, body: given, body_file, due, place } => {
            let description = body(&given, body_file.as_deref())?;
            propose(context, output, place.open(context)?, Change::NewMilestone { title, description, due })
        }
        Milestone::Close { number, place } => {
            let (top, forge) = place.open(context)?;
            let title = named(&top, forge, number)?.title;
            propose(context, output, (top, forge), Change::CloseMilestone { number, title })
        }
        Milestone::Reopen { number, place } => {
            let (top, forge) = place.open(context)?;
            let title = named(&top, forge, number)?.title;
            propose(context, output, (top, forge), Change::ReopenMilestone { number, title })
        }
    }
}
