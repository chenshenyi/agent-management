//! 等待核可的命令，跟右側欄「核可」分頁同一組動作。核可、退回與改字只給使用者用。

use std::env;
use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use serde_json::{Value, json};

use crate::actions::session::SESSION_ENV;
use crate::actions::{Context, approval};
use crate::cli::output::Output;
use crate::model::approval::kind::{SERVICES, covers};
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
    /// Number of the MR or issue, Jira key, or tag of the release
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
    /// Propose an item and wait for approval
    Add(Box<Given>),
    /// Approve and send (agents cannot use this)
    Approve { id: String },
    /// Reject; a reason is passed on to the session that proposed it (agents cannot use this)
    Reject {
        id: String,
        #[arg(long, default_value = "")]
        reason: String,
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

/// 擋 agent 順手替使用者核可。不是安全邊界：同一個使用者的程式要改檔案還是改得到
fn only_user() -> Outcome {
    if env::var_os("CLAUDECODE").is_some() {
        return Err(Problem::Refused(
            tr("Only the user can run this command; an agent cannot decide for them").to_owned(),
        ));
    }
    Ok(())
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

fn value(item: &Item) -> Value {
    let mut all = serde_json::to_value(item).unwrap_or_default();
    if let Some(fields) = all.as_object_mut() {
        fields.insert("label".to_owned(), approval::label(&item.kind).into());
        fields.insert("facts".to_owned(), approval::facts(item).into());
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

fn shown(item: &Item) -> Vec<String> {
    let mut lines = vec![heading(item), item.directory.display().to_string()];
    lines.extend([&item.note, &item.url].into_iter().filter(|one| !one.is_empty()).cloned());
    lines.extend(item.content.whole().lines().map(str::to_owned));
    lines
}

fn kinds(output: Output) {
    let all = SERVICES.iter().flat_map(|service| {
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
    let item = approval::finish(context, &approval::begin(context, id)?)?;
    if item.state != State::Done {
        return Err(Problem::Fatal(item.note));
    }
    output.emit(&value(&item), &[if item.url.is_empty() { item.note.clone() } else { item.url.clone() }]);
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Approval) -> Outcome {
    let emit = |item: &Item| output.emit(&value(item), &[heading(item)]);
    match action {
        Approval::Kinds => kinds(output),
        Approval::List { all, kind, dir } => {
            let mut found = approval::list(context, Some(&directory(dir)?))?;
            let wanted = |one: &Item| kind.iter().any(|name| covers(name, &one.kind));
            found.retain(|one| (all || !one.state.handled()) && (kind.is_empty() || wanted(one)));
            let lines: Vec<String> = found.iter().map(heading).collect();
            output.emit(&Value::Array(found.iter().map(value).collect()), &lines);
        }
        Approval::Show { id } => {
            let item = approval::get(context, &id)?;
            output.emit(&value(&item), &shown(&item));
        }
        Approval::Add(given) => {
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
                ..Content::default()
            };
            let session = env::var(SESSION_ENV).ok();
            emit(&approval::add(context, &directory(given.dir)?, &given.kind, wording, session.as_deref())?);
        }
        Approval::Approve { id } => {
            only_user()?;
            approve(context, output, &id)?;
        }
        Approval::Reject { id, reason } => {
            only_user()?;
            let message = approval::reject(context, &id, &reason)?;
            output.emit(&json!({ "message": message }), &[message]);
        }
        Approval::Edit { id, title, body } => {
            only_user()?;
            emit(&approval::edit(context, &id, title.as_deref(), body.as_deref())?);
        }
        Approval::Rm { id } => approval::remove(context, &id)?,
        Approval::Clear { dir } => {
            let count = approval::clear(context, &directory(dir)?)?;
            output.emit(&json!({ "removed": count }), &[trn!(count, "Cleared {count} item" | "Cleared {count} items")]);
        }
    }
    Ok(())
}
