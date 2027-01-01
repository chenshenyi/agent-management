//! issue 的命令，跟右側欄的 issue 分頁同一份資料。改網站的只提出核可卡片：agent 也能跑這些命令。

use std::env;
use std::iter;
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand, ValueEnum};
use serde_json::json;

use super::place::{Place, proposed};
use crate::actions::Context;
use crate::actions::remote::tracker::{self, Change};
use crate::actions::session::SESSION_ENV;
use crate::cli::output::Output;
use crate::cli::work::approval::body;
use crate::model::approval::edit::Edit;
use am_core::locale::{tr, tr_in};
use am_core::problem::{Outcome, Problem};
use am_forge::Forge;
use am_forge::tracker::choices::choices;
use am_forge::tracker::issue::{self, Detail, Ticket};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Which {
    Open,
    Closed,
}

#[derive(Debug, Subcommand)]
pub enum Issue {
    /// Issues of the repo, those assigned to you first
    List {
        #[arg(long, value_enum, default_value = "open")]
        state: Which,
        /// Only those assigned to you
        #[arg(long)]
        mine: bool,
        /// Only those with this text in the title, number or a label
        #[arg(long)]
        search: Option<String>,
        #[command(flatten)]
        place: Place,
    },
    /// Title, state, description and comments of an issue
    View {
        number: u64,
        #[command(flatten)]
        place: Place,
    },
    /// Propose a comment on an issue; nothing is sent until the user approves it in Approvals
    Comment {
        number: u64,
        /// Contents (markdown)
        #[arg(long, default_value = "")]
        body: String,
        /// Read the contents from a file; `-` is stdin
        #[arg(long, conflicts_with = "body")]
        body_file: Option<PathBuf>,
        #[command(flatten)]
        place: Place,
    },
    /// Propose a change to one of your comments on an issue; it is changed only after the user approves it in Approvals
    EditComment {
        number: u64,
        /// Which comment; `issue view --json` lists their ids
        comment: String,
        /// The new contents (markdown)
        #[arg(long, default_value = "")]
        body: String,
        /// Read the contents from a file; `-` is stdin
        #[arg(long, conflicts_with = "body")]
        body_file: Option<PathBuf>,
        #[command(flatten)]
        place: Place,
    },
    /// Propose closing an issue; it is closed only after the user approves it in Approvals
    Close {
        number: u64,
        /// Comment to leave when closing
        #[arg(long, default_value = "")]
        body: String,
        #[command(flatten)]
        place: Place,
    },
    /// Propose reopening an issue; it is reopened only after the user approves it in Approvals
    Reopen {
        number: u64,
        #[command(flatten)]
        place: Place,
    },
    /// Propose a new issue; it is opened only after the user approves it in Approvals
    Create {
        #[arg(long)]
        title: String,
        /// Contents (markdown)
        #[arg(long, default_value = "")]
        body: String,
        /// Read the contents from a file; `-` is stdin
        #[arg(long, conflicts_with = "body")]
        body_file: Option<PathBuf>,
        /// Label on the website (repeatable)
        #[arg(long)]
        label: Vec<String>,
        /// Name of the milestone
        #[arg(long, default_value = "")]
        milestone: String,
        #[command(flatten)]
        place: Place,
    },
    /// Propose changing the labels, assignees or milestone of an issue; only what you name is changed, after the user approves it in Approvals
    Edit {
        number: u64,
        /// Label to add (repeatable)
        #[arg(long)]
        add_label: Vec<String>,
        /// Label to remove (repeatable)
        #[arg(long)]
        remove_label: Vec<String>,
        /// User name to assign (repeatable)
        #[arg(long)]
        add_assignee: Vec<String>,
        /// User name to unassign (repeatable)
        #[arg(long)]
        remove_assignee: Vec<String>,
        /// Name of the milestone to move it to
        #[arg(long)]
        milestone: Option<String>,
        /// Remove it from its milestone
        #[arg(long, conflicts_with = "milestone")]
        no_milestone: bool,
        #[command(flatten)]
        words: Words,
        #[command(flatten)]
        place: Place,
    },
    /// Labels, people and open milestones of the repo that an issue can be given
    Choices {
        #[command(flatten)]
        place: Place,
    },
    /// Hand an issue to an agent: its content goes to a session
    Send {
        number: u64,
        /// The session to send it to; a new one when omitted
        #[arg(long)]
        session: Option<String>,
        #[command(flatten)]
        place: Place,
    },
}

/// 換掉的標題與內文
#[derive(Debug, Args)]
pub struct Words {
    /// The new title
    #[arg(long)]
    title: Option<String>,
    /// The new description (markdown), instead of the old one
    #[arg(long)]
    body: Option<String>,
    /// Read the new description from a file; `-` is stdin
    #[arg(long, conflicts_with = "body")]
    body_file: Option<PathBuf>,
}

impl Issue {
    /// 會改網站的：只提出核可卡片
    pub const fn proposes(&self) -> bool {
        matches!(
            self,
            Self::Comment { .. }
                | Self::EditComment { .. }
                | Self::Close { .. }
                | Self::Reopen { .. }
                | Self::Create { .. }
                | Self::Edit { .. }
        )
    }
}

fn row(one: &Ticket) -> String {
    format!("  {} {}  {}  {}", one.reference, one.title, one.note, one.url)
}

fn lines(found: &Detail) -> Vec<String> {
    let one = &found.ticket;
    let state = if one.open { tr_in("state", "Open") } else { tr("Closed") };
    let mut lines = vec![format!("{} {}  {state}  {}", one.reference, one.title, one.url)];
    let facts = [one.labels.join(tr(", ")), one.note.clone(), one.milestone.clone()];
    lines.extend(Some(facts.into_iter().filter(|fact| !fact.is_empty()).collect::<Vec<_>>().join(" · ")));
    lines.extend([String::new(), found.body.clone()]);
    for said in &found.comments {
        lines.extend([String::new(), format!("── {}", said.author), said.body.clone()]);
    }
    lines
}

fn propose(context: &Context, output: Output, place: Place, change: Change) -> Outcome {
    let (top, forge) = place.open(context)?;
    propose_in(context, output, (&top, forge), change)
}

fn propose_in(context: &Context, output: Output, (top, forge): (&Path, Forge), change: Change) -> Outcome {
    let session = env::var(SESSION_ENV).ok();
    let item = tracker::propose(context, top, forge, change, session.as_deref())?;
    proposed(output, &item);
    Ok(())
}

fn edit(names: [Vec<String>; 4], milestone: Option<String>, no_milestone: bool) -> Outcome<Edit> {
    if milestone.as_ref().is_some_and(|name| name.trim().is_empty()) {
        return Err(Problem::Refused(tr("Use --no-milestone to remove it from its milestone").to_owned()));
    }
    let [add_labels, remove_labels, assign, unassign] = names;
    let milestone = milestone.or_else(|| no_milestone.then(String::new));
    Ok(Edit { add_labels, remove_labels, assign, unassign, milestone, ..Edit::default() })
}

/// 換內文的卡片記著現在網站上的：核可時已經不一樣就不送
fn reword(context: &Context, output: Output, place: Place, (number, edit): (u64, Edit), words: Words) -> Outcome {
    let Words { title, body: given, body_file } = words;
    let (top, forge) = place.open(context)?;
    let describe = given.is_some() || body_file.is_some();
    let edit = Edit { title, describe, ..edit };
    let (body, before) = if describe {
        let text = body(given.as_deref().unwrap_or_default(), body_file.as_deref())?;
        (text, issue::detail(&top, forge, number).map_err(Problem::Refused)?.body)
    } else {
        (String::new(), String::new())
    };
    propose_in(context, output, (&top, forge), Change::Edit { number, edit, body, before })
}

fn show_choices(context: &Context, output: Output, place: Place) -> Outcome {
    let (top, forge) = place.open(context)?;
    let found = choices(&top, forge).map_err(Problem::Refused)?;
    let named = [(tr("Labels"), &found.labels), (tr("Assignees"), &found.people), (tr("Milestone"), &found.milestones)];
    let lines = named
        .into_iter()
        .flat_map(|(title, names)| iter::once(title.to_owned()).chain(names.iter().map(|name| format!("  {name}"))));
    output.emit(&json!(found), &lines.collect::<Vec<_>>());
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Issue) -> Outcome {
    match action {
        Issue::List { state, mine, search, place } => {
            let (top, forge) = place.open(context)?;
            let mut found = issue::list(&top, forge, state == Which::Open, mine).map_err(Problem::Refused)?;
            found.retain(|one| one.matches(search.as_deref().unwrap_or_default()));
            output.emit(&json!(found), &found.iter().map(row).collect::<Vec<_>>());
            Ok(())
        }
        Issue::View { number, place } => {
            let (top, forge) = place.open(context)?;
            let found = issue::detail(&top, forge, number).map_err(Problem::Refused)?;
            output.emit(&json!(found), &lines(&found));
            Ok(())
        }
        Issue::Comment { number, body: given, body_file, place } => {
            let body = body(&given, body_file.as_deref())?;
            propose(context, output, place, Change::Comment { number, body })
        }
        Issue::EditComment { number, comment, body: given, body_file, place } => {
            let body = body(&given, body_file.as_deref())?;
            let (top, forge) = place.open(context)?;
            let session = env::var(SESSION_ENV).ok();
            let item = tracker::amend(context, (&top, forge), (number, &comment), body, session.as_deref())?;
            proposed(output, &item);
            Ok(())
        }
        Issue::Close { number, body: comment, place } => {
            propose(context, output, place, Change::Close { number, comment })
        }
        Issue::Reopen { number, place } => propose(context, output, place, Change::Reopen { number }),
        Issue::Create { title, body: given, body_file, label, milestone, place } => {
            let body = body(&given, body_file.as_deref())?;
            propose(context, output, place, Change::Open { title, body, labels: label, milestone })
        }
        Issue::Edit {
            number,
            add_label,
            remove_label,
            add_assignee,
            remove_assignee,
            milestone,
            no_milestone,
            words,
            place,
        } => {
            let names = [add_label, remove_label, add_assignee, remove_assignee];
            let edit = edit(names, milestone, no_milestone)?;
            reword(context, output, place, (number, edit), words)
        }
        Issue::Choices { place } => show_choices(context, output, place),
        Issue::Send { number, session, place } => {
            let (top, forge) = place.open(context)?;
            let url = issue::detail(&top, forge, number).map_err(Problem::Refused)?.ticket.url;
            let told = tracker::hand_over(context, &top, &url, session.as_deref())?;
            output.emit(&json!({ "message": told }), &[told]);
            Ok(())
        }
    }
}
