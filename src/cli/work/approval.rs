//! 等待核可的命令，跟右側欄「核可」分頁同一組動作。核可、退回與改字只給使用者用。

use std::env;
use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use serde_json::{Value, json};

use crate::actions;
use crate::actions::session::SESSION_ENV;
use crate::actions::{Context, approval, inspect};
use crate::cli::folder;
use crate::cli::output::Output;
use crate::model::approval::kind::{SERVICES, covers};
use crate::model::approval::reply::{Link, Reply};
use crate::model::approval::{Content, Item, State, Verdict};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};

#[derive(Debug, Args)]
pub struct Given {
    /// Category, such as `github:pr` (`kinds` lists all of them)
    kind: String,
    #[arg(long, default_value = "")]
    title: String,
    /// Contents (markdown)
    #[arg(long, default_value = "")]
    body: String,
    /// Read the contents from a file; `-` is stdin
    #[arg(long, conflicts_with = "body")]
    body_file: Option<PathBuf>,
    /// Number of the MR or issue, Jira key, tag of the release, or how to open it on the phone (`acceptance:real-device`)
    #[arg(long, default_value = "")]
    target: String,
    /// Branch to push or open an MR from; the current one when omitted
    #[arg(long, default_value = "")]
    branch: String,
    /// For an MR: branch to merge into; the default branch of the repo when omitted
    #[arg(long, default_value = "")]
    base: String,
    /// Required for merging and for comments on code; the current commit when omitted for pushes, MRs and releases
    #[arg(long, default_value = "")]
    commit: String,
    /// Jira project key
    #[arg(long, default_value = "")]
    project: String,
    /// Type of the Jira issue, such as Task
    #[arg(long = "type", default_value = "")]
    issue_type: String,
    /// Status to move the Jira issue to
    #[arg(long, default_value = "")]
    status: String,
    /// File to leave the review comment on (with `--line` and `--commit`)
    #[arg(long, default_value = "", requires = "line")]
    file: String,
    #[arg(long, requires = "file")]
    line: Option<u32>,
    /// Open it as a draft
    #[arg(long)]
    draft: bool,
    /// Squash when merging
    #[arg(long)]
    squash: bool,
    /// Verdict of a whole review (`github:submit-review`)
    #[arg(long, value_enum)]
    verdict: Option<Verdict>,
    /// Image to show on an `acceptance:*` card, such as a screenshot (repeatable, PNG or JPEG)
    #[arg(long)]
    attach: Vec<PathBuf>,
    /// One choice of a `question` (repeatable)
    #[arg(long)]
    option: Vec<String>,
    /// Any number can be chosen
    #[arg(long)]
    multi: bool,
    /// Number of the option you recommend, counting from 1
    #[arg(long)]
    recommend: Option<usize>,
    /// Web page to open from a question, acceptance or proposal: `text=https://…` (repeatable)
    #[arg(long)]
    link: Vec<String>,
    /// Item that this one replaces; refused, with the answer, when it was already handled
    #[arg(long)]
    replaces: Option<String>,
    /// The current folder when omitted
    #[arg(long)]
    dir: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum Approval {
    /// List all categories
    Kinds,
    /// List what is waiting for approval in a folder (and below it)
    List {
        /// Also list the ones already handled
        #[arg(long)]
        all: bool,
        /// Only this category (repeatable): `github`, `github/pr` (everything about PRs) or `github:pr` (opening one)
        #[arg(long)]
        kind: Vec<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Show everything about an item
    Show { id: String },
    /// Where the images of an item are; `--open` opens one
    Image {
        id: String,
        /// Which one, counting from 1
        number: Option<usize>,
        #[arg(long)]
        open: bool,
    },
    /// Propose an item and wait for approval
    Add(Box<Given>),
    /// Approve and send (agents cannot use this)
    Approve {
        id: String,
        /// For an acceptance: passed on to the session that asked
        #[arg(long, default_value = "")]
        comment: String,
        /// Start a session to continue when the one that asked is gone
        #[arg(long)]
        new_session: bool,
    },
    /// Answer a question; the session that asked continues with it (agents cannot use this)
    Answer {
        id: String,
        /// Number of the chosen option, counting from 1 (repeatable)
        #[arg(long)]
        pick: Vec<usize>,
        #[arg(long, default_value = "")]
        comment: String,
        /// Start a session to continue when the one that asked is gone
        #[arg(long)]
        new_session: bool,
    },
    /// Reject; a reason is passed on to the session that proposed it (agents cannot use this)
    Reject {
        id: String,
        #[arg(long, default_value = "")]
        reason: String,
        /// Start a session to continue when the one that asked is gone
        #[arg(long)]
        new_session: bool,
    },
    /// Change the title or contents before approving (agents cannot use this)
    Edit {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        body: Option<String>,
    },
    /// Withdraw an item and take it off the list
    Rm { id: String },
    /// Clear the handled items of a folder
    Clear {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn only_user() -> Outcome {
    actions::only_user(tr("Only the user can run this command; an agent cannot decide for them"))
}

pub fn body(given: &str, file: Option<&Path>) -> Outcome<String> {
    match file {
        None => Ok(given.to_owned()),
        Some(path) if path == Path::new("-") => {
            let mut text = String::new();
            io::stdin()
                .read_to_string(&mut text)
                .map_err(|error| Problem::Fatal(trf!("Could not read stdin: {error}", error)))?;
            Ok(text)
        }
        Some(path) => fs::read_to_string(path).map_err(|error| Problem::io(tr("read"), path, &error)),
    }
}

fn value(context: &Context, item: &Item) -> Value {
    let mut all = serde_json::to_value(item).unwrap_or_default();
    if let Some(fields) = all.as_object_mut() {
        fields.insert("label".to_owned(), approval::label(&item.kind).into());
        fields.insert("facts".to_owned(), approval::facts(item).into());
        let images: Vec<String> = context.approvals.images(item).iter().map(|one| one.display().to_string()).collect();
        fields.insert("images".to_owned(), images.into());
    }
    all
}

fn heading(item: &Item) -> String {
    let label = approval::label(&item.kind);
    let mut parts = vec![item.id.clone(), item.state.label().to_owned(), label, item.content.title.clone()];
    parts.push(approval::facts(item));
    parts.retain(|one| !one.is_empty());
    parts.join("  ")
}

fn shown(context: &Context, item: &Item) -> Vec<String> {
    let mut lines = vec![heading(item), item.directory.display().to_string()];
    lines.extend([&item.note, &item.url].into_iter().filter(|one| !one.is_empty()).cloned());
    let picks = item.reply.as_ref().map_or(&[][..], |reply| &reply.picks);
    lines.extend((1..).zip(&item.content.options).map(|(number, option)| {
        let mark = if picks.contains(&number) { "x" } else { " " };
        format!("{number}. [{mark}] {option}")
    }));
    lines.extend(item.reply.iter().map(|reply| reply.comment.clone()).filter(|one| !one.is_empty()));
    lines.extend(item.content.links.iter().map(|link| format!("{}  {}", link.label, link.url)));
    lines.extend(item.content.whole().lines().map(str::to_owned));
    lines.extend(context.approvals.images(item).iter().map(|one| one.display().to_string()));
    lines
}

/// 驗收被移除時不列它的分類：提了會被拒絕
fn kinds(context: &Context, output: Output) {
    let offered = SERVICES.iter().filter(|one| one.id != approval::ACCEPTANCE || context.enabled(approval::ACCEPTANCE));
    let all = offered.flat_map(|service| {
        service.kinds().map(move |(group, kind)| {
            (format!("{}:{}", service.id, kind.id), service.label.tr(), group, kind.label.tr())
        })
    });
    let (values, lines): (Vec<Value>, Vec<String>) = all
        .map(|(id, service, group, label)| {
            (
                json!({ "id": id, "service": service, "group": group.id, "label": label }),
                format!("{id}  {service} · {label}"),
            )
        })
        .unzip();
    output.emit(&Value::Array(values), &lines);
}

fn approve(context: &Context, output: Output, id: &str) -> Outcome {
    settle(context, output, &approval::begin(context, id)?)
}

/// 送出並印出結果
fn settle(context: &Context, output: Output, started: &Item) -> Outcome {
    let item = approval::finish(context, started)?;
    if item.state != State::Done {
        return Err(Problem::Fatal(item.note));
    }
    output.emit(&value(context, &item), &[if item.url.is_empty() { item.note.clone() } else { item.url.clone() }]);
    Ok(())
}

/// 附的圖片：列出位置，或打開其中一張
fn image(context: &Context, output: Output, id: &str, number: Option<usize>, open: bool) -> Outcome {
    let mut found = context.approvals.images(&approval::get(context, id)?);
    let missing = || Problem::Refused(tr("This item has no such image").to_owned());
    if let Some(number) = number {
        found = vec![number.checked_sub(1).and_then(|at| found.get(at).cloned()).ok_or_else(missing)?];
    }
    let first = found.first().ok_or_else(missing)?;
    if open {
        return inspect::open_file(context, first);
    }
    let lines: Vec<String> = found.iter().map(|one| one.display().to_string()).collect();
    output.emit(&json!({ "images": lines }), &lines);
    Ok(())
}

fn add(context: &Context, given: Given) -> Outcome<Item> {
    let wording = Content {
        body: body(&given.body, given.body_file.as_deref())?,
        title: given.title,
        target: given.target,
        branch: given.branch,
        base: given.base,
        commit: given.commit,
        project: given.project,
        issue_type: given.issue_type,
        status: given.status,
        file: given.file,
        line: given.line,
        draft: given.draft,
        squash: given.squash,
        verdict: given.verdict,
        options: given.option,
        multi: given.multi,
        recommend: given.recommend,
        links: given.link.iter().map(|one| Link::parse(one)).collect(),
        images: given.attach.iter().map(|one| one.to_string_lossy().into_owned()).collect(),
        ..Content::default()
    };
    let session = env::var(SESSION_ENV).ok();
    let (directory, replaces) = (folder(given.dir)?, given.replaces.as_deref());
    approval::add_replacing(context, &directory, &given.kind, wording, session.as_deref(), replaces)
}

pub fn run(context: &Context, output: Output, action: Approval) -> Outcome {
    let emit = |item: &Item| output.emit(&value(context, item), &[heading(item)]);
    match action {
        Approval::Kinds => kinds(context, output),
        Approval::List { all, kind, dir } => {
            let mut found = approval::list(context, Some(&folder(dir)?))?;
            let wanted = |one: &Item| kind.iter().any(|name| covers(name, &one.kind));
            found.retain(|one| (all || !one.state.handled()) && (kind.is_empty() || wanted(one)));
            let lines: Vec<String> = found.iter().map(heading).collect();
            output.emit(&Value::Array(found.iter().map(|one| value(context, one)).collect()), &lines);
        }
        Approval::Show { id } => {
            let item = approval::get(context, &id)?;
            output.emit(&value(context, &item), &shown(context, &item));
        }
        Approval::Image { id, number, open } => image(context, output, &id, number, open)?,
        Approval::Add(given) => emit(&add(context, *given)?),
        Approval::Approve { id, comment, new_session } => {
            only_user()?;
            if comment.is_empty() && !new_session {
                return approve(context, output, &id);
            }
            settle(
                context,
                output,
                &approval::answer(context, &id, Reply { comment, new_session, ..Reply::default() })?,
            )?;
        }
        Approval::Answer { id, pick, comment, new_session } => {
            only_user()?;
            settle(context, output, &approval::answer(context, &id, Reply { picks: pick, comment, new_session })?)?;
        }
        Approval::Reject { id, reason, new_session } => {
            only_user()?;
            let message = approval::reject(context, &id, &reason, new_session)?;
            output.emit(&json!({ "message": message }), &[message]);
        }
        Approval::Edit { id, title, body } => {
            only_user()?;
            emit(&approval::edit(context, &id, title.as_deref(), body.as_deref())?);
        }
        Approval::Rm { id } => approval::remove(context, &id)?,
        Approval::Clear { dir } => {
            let count = approval::clear(context, &folder(dir)?)?;
            output.emit(&json!({ "removed": count }), &[trn!(count, "Cleared {count} item" | "Cleared {count} items")]);
        }
    }
    Ok(())
}
