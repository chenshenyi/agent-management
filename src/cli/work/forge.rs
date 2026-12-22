//! `github` 與 `gitlab`：各自的 MR 與 issue，跟右側欄的分頁、側欄卡片查同一份資料。

use std::env;
use std::iter;
use std::path::PathBuf;
use std::slice;

use clap::Subcommand;
use serde_json::json;

use crate::actions::inspect::{self, Target};
use crate::actions::{Context, plugins, remote};
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::board::{self, Board, Entry};
use am_git::changes;

#[derive(Debug, Subcommand)]
pub enum Host {
    /// Overview of MRs and issues (the tab in the right sidebar): the MR of the current branch, open MRs and issues
    Board {
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Open an item in the browser (`#12`, `!12`)
        #[arg(long)]
        open: Option<String>,
    },
    /// Let AI write the title and description of an MR for the current branch and put it in Approvals; nothing is sent
    /// until you approve it
    Draft {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Latest MR of the current branch (sidebar card)
    Mr {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn entries(board: &Board) -> impl Iterator<Item = &Entry> {
    let current = board.current.iter().flat_map(|one| iter::once(&one.request).chain(&one.closes));
    current.chain(&board.requests).chain(&board.issues)
}

fn line(entry: &Entry) -> String {
    format!("  {} {}  {}  {}", entry.reference, entry.title, entry.note, entry.url)
}

fn lines(board: &Board) -> Vec<String> {
    let mut found = vec![trf!("Current branch: {branch}", branch = board.branch)];
    if let Some(current) = &board.current {
        found.push(line(&current.request));
        found.extend(current.facts.iter().map(|one| format!("    {}", one.text)));
        found.extend(
            current
                .closes
                .iter()
                .map(|one| trf!("    closes {reference} {title}", reference = one.reference, title = one.title)),
        );
    } else {
        found.push(tr("  No MR").to_owned());
    }
    found.push(tr("Open MRs").to_owned());
    found.extend(board.requests.iter().map(line));
    found.push(tr("Open issues").to_owned());
    found.extend(board.issues.iter().map(line));
    found.extend(board.problems.iter().cloned());
    found
}

/// 所在 repo 的最上層與目前分支
fn place(dir: Option<PathBuf>) -> Outcome<(PathBuf, String)> {
    let current = || {
        env::current_dir().map_err(|error| Problem::Fatal(trf!("Could not read the current folder: {error}", error)))
    };
    let target = Target::open(&dir.map_or_else(current, Ok)?)?;
    let top = target.top.ok_or_else(|| Problem::Refused(tr("This is not a git repo").to_owned()))?;
    let branch = changes::branch(&top);
    Ok((top, branch))
}

pub fn run(context: &Context, output: Output, forge: Forge, action: Host) -> Outcome {
    plugins::require(
        context,
        match forge {
            Forge::GitHub => "github",
            Forge::GitLab => "gitlab",
        },
    )?;
    match action {
        Host::Board { dir, open } => overview(output, forge, dir, open.as_deref()),
        Host::Draft { dir } => draft(context, output, forge, dir),
        Host::Mr { dir } => merge_request(output, forge, dir),
    }
}

fn overview(output: Output, forge: Forge, dir: Option<PathBuf>, open: Option<&str>) -> Outcome {
    let (top, branch) = place(dir)?;
    let found = board::fetch(&top, &branch, forge).map_err(Problem::Refused)?;
    if let Some(reference) = open {
        let entry = entries(&found)
            .find(|one| one.reference == reference)
            .ok_or_else(|| Problem::Refused(trf!("{reference} is not in the list", reference)))?;
        inspect::open_url(&entry.url)?;
        output.emit(&json!({ "url": entry.url }), slice::from_ref(&entry.url));
        return Ok(());
    }
    output.emit(&json!(found), &lines(&found));
    Ok(())
}

fn draft(context: &Context, output: Output, forge: Forge, dir: Option<PathBuf>) -> Outcome {
    plugins::require(context, "approval")?;
    plugins::require(context, "ai-commit")?;
    let (top, _) = place(dir)?;
    let item = remote::draft(context, &Target::open(&top)?, forge)?;
    let lines = [
        trf!("Waiting for approval: {id}", id = item.id),
        item.content.title.clone(),
        String::new(),
        item.content.body.clone(),
    ];
    let value = json!({ "id": item.id, "kind": item.kind, "branch": item.content.branch, "base": item.content.base,
                        "title": item.content.title, "body": item.content.body });
    output.emit(&value, &lines);
    Ok(())
}

fn merge_request(output: Output, forge: Forge, dir: Option<PathBuf>) -> Outcome {
    let (top, branch) = place(dir)?;
    let found = am_forge::lookup(&top, &branch, forge);
    let value = found.as_ref().map_or_else(
        || json!({ "branch": branch, "mr": null }),
        |one| json!({ "branch": branch, "mr": { "number": one.number, "state": one.state.name(), "url": one.url } }),
    );
    let line = found.map_or_else(
        || {
            trf!(
                "{branch}: no MR on {name} (or its command-line tool is not installed or signed in)",
                branch,
                name = forge.name()
            )
        },
        |one| {
            trf!(
                "{branch}: {reference} {state} {url}",
                branch,
                reference = one.reference(),
                state = one.state.label(),
                url = one.url
            )
        },
    );
    output.emit(&value, &[line]);
    Ok(())
}
