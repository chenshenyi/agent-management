//! `mr`（`github`、`gitlab` 是指定哪一家的同一組）、`issue`、`milestone`、`release`、`pipeline`、`tag`：
//! 跟右側欄的分頁、側欄卡片查同一份資料。

mod inbox;
mod issue;
mod milestone;
mod pipeline;
mod place;
mod release;
pub mod request;
pub mod review;
mod tag;

use crate::actions::worktree::jj;
use std::env;
use std::iter;
use std::path::{Path, PathBuf};
use std::slice;

use clap::{Subcommand, ValueEnum};
use serde_json::json;

use crate::actions::inspect::{self, Target};
use crate::actions::remote::apply;
use crate::actions::remote::feedback::{self, About};
use crate::actions::remote::tracker::{self, Change};
use crate::actions::remote::{Opening, hosting, watch};
use crate::actions::session::SESSION_ENV;
use crate::actions::{Context, remote};
use crate::cli::folder;
use crate::cli::output::Output;
use crate::cli::work::approval::body;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_forge::board::{self, Board, Entry, search};
use am_forge::pull;
use am_forge::{Forge, MrState};
use am_git::rewrite::Apply;
use place::proposed;

#[derive(Debug, Subcommand)]
pub enum Hosted {
    /// MRs of the repo, on GitHub or GitLab
    #[command(subcommand)]
    Mr(Host),
    /// Notifications waiting for you on GitHub and GitLab, of all repos
    #[command(subcommand)]
    Inbox(inbox::Inbox),
    /// Issues of the repo
    #[command(subcommand)]
    Issue(issue::Issue),
    /// Milestones of the repo
    #[command(subcommand)]
    Milestone(milestone::Milestone),
    /// Releases of the repo
    #[command(subcommand)]
    Release(release::Release),
    /// Pipelines of the repo (workflow runs on GitHub)
    #[command(subcommand)]
    Pipeline(pipeline::Pipeline),
    /// Tags of the git repo
    #[command(subcommand)]
    Tag(tag::Tag),
    /// The `mr` commands, always on GitHub
    #[command(subcommand)]
    Github(Host),
    /// The `mr` commands, always on GitLab
    #[command(subcommand)]
    Gitlab(Host),
    /// Review an MR on GitHub or GitLab here: see its changes, comment on lines and submit everything as one review
    #[command(subcommand)]
    Review(review::Review),
}

pub fn hosted(context: &Context, output: Output, action: Hosted) -> Outcome {
    match action {
        Hosted::Mr(action) => run(context, output, None, action),
        Hosted::Github(action) => run(context, output, Some(Forge::GitHub), action),
        Hosted::Gitlab(action) => run(context, output, Some(Forge::GitLab), action),
        Hosted::Inbox(action) => inbox::run(context, output, action),
        Hosted::Issue(action) => issue::run(context, output, action),
        Hosted::Milestone(action) => milestone::run(context, output, action),
        Hosted::Release(action) => release::run(context, output, action),
        Hosted::Pipeline(action) => pipeline::run(context, output, action),
        Hosted::Tag(action) => tag::run(output, action),
        Hosted::Review(action) => review::run(context, output, action),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum State {
    /// Drafts too
    Open,
    Merged,
    /// Closed without merging
    Closed,
}

#[derive(Debug, Subcommand)]
pub enum Host {
    /// Overview of MRs (the tab in the right sidebar): the MR of the current branch, the MRs you have to handle
    /// (waiting for your review, unread, yours with failed checks or requested changes), other open MRs
    Board {
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Open an item in the browser (`#12`, `!12`)
        #[arg(long)]
        open: Option<String>,
    },
    /// MRs in one state, the ones that changed last first
    List {
        #[arg(long, value_enum, default_value = "open")]
        state: State,
        /// Only what the website finds for this text
        #[arg(long, default_value = "")]
        search: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Mark the notifications of an MR (to-dos on GitLab) as read on the website
    Read {
        /// The MR (`#12`, `!12`); `board` lists the unread ones first
        reference: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Let AI write the title and description of an MR for the current branch and put it in Approvals; nothing is sent
    /// until you approve it
    Draft {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Propose opening an MR for the current branch with the title and description you give; the branch is pushed and the
    /// MR opened only after the user approves it in Approvals
    Create {
        #[arg(long)]
        title: String,
        /// Contents (markdown)
        #[arg(long, default_value = "")]
        body: String,
        /// Read the contents from a file; `-` is stdin
        #[arg(long, conflicts_with = "body")]
        body_file: Option<PathBuf>,
        /// Branch to merge into; the default branch of the repo when omitted
        #[arg(long, default_value = "")]
        base: String,
        /// Open it as a draft
        #[arg(long)]
        draft: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Send the failed checks (with their logs) or the open review comments of the current MR to a session
    Send {
        #[arg(value_enum)]
        about: About,
        /// Only the one with this address (repeatable; `board --json` lists them); all of them when omitted
        #[arg(long)]
        only: Vec<String>,
        /// The session to send it to; the topmost one of the folder when omitted, a new one if there is none
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Tell a session about news on an MR while the window is open: new comments, failed checks, requested changes,
    /// approvals, merged or closed. Looks every five minutes; each piece of news uses quota
    Follow {
        /// The MR (`12`, an address or a branch); the one of the current branch when omitted
        which: Option<String>,
        /// The session to tell; the topmost one of the folder when omitted
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Stop telling it
        #[arg(long, conflicts_with = "which")]
        stop: bool,
        /// Look at every followed MR now
        #[arg(long, conflicts_with_all = ["which", "session", "stop"])]
        check: bool,
    },
    /// Apply the changes of a merged MR to the current branch as new local commits; nothing is pushed
    CherryPick {
        /// The number of the MR (`12`, `#12`, `!12`)
        reference: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Make local commits on the current branch that undo a merged MR; nothing is pushed
    Revert {
        /// The number of the MR (`12`, `#12`, `!12`)
        reference: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    #[command(flatten)]
    Request(request::Request),
    /// Latest MR of the current branch (sidebar card)
    #[command(visible_alias = "mr")]
    Latest {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn entries(board: &Board) -> impl Iterator<Item = &Entry> {
    let current = board.current.iter().flat_map(|one| iter::once(&one.request).chain(&one.closes));
    current.chain(&board.pending).chain(&board.requests).chain(&board.merged)
}

fn line(entry: &Entry) -> String {
    format!("  {} {}  {}  {}", entry.reference, entry.title, entry.note, entry.url)
}

fn lines(board: &Board) -> Vec<String> {
    let mut found = vec![trf!("Current branch: {branch}", branch = board.branch)];
    if let Some(current) = &board.current {
        found.push(line(&current.request));
        found.extend(current.facts.iter().map(|one| format!("    {}", one.text)));
        found.extend(current.failed.iter().map(|one| format!("    ✗ {}  {}", one.name, one.url)));
        found.extend(current.comments.iter().map(|one| {
            let said = one.body.lines().next().unwrap_or_default();
            format!("    {} {}: {said}  {}", one.place(), one.author, one.url)
        }));
        found.extend(
            current
                .closes
                .iter()
                .map(|one| trf!("    closes {reference} {title}", reference = one.reference, title = one.title)),
        );
    } else {
        found.push(tr("  No MR").to_owned());
    }
    if !board.pending.is_empty() {
        found.push(tr("To handle").to_owned());
        found.extend(board.pending.iter().map(|one| {
            let reasons = one.reasons.iter().map(|reason| reason.label()).collect::<Vec<_>>().join(tr(", "));
            format!("  {} {}  {reasons}  {}", one.reference, one.title, one.url)
        }));
    }
    found.push(if board.pending.is_empty() { tr("Open MRs") } else { tr("Other open MRs") }.to_owned());
    found.extend(board.rest().map(line));
    if !board.merged.is_empty() {
        found.push(trf!("Recently merged into {branch}", branch = board.branch));
        found.extend(board.merged.iter().map(line));
    }
    found.extend(board.problems.iter().cloned());
    found
}

/// 所在 repo 的最上層、目前分支與要問的那一家；`forge` 是使用者指定的
fn place(context: &Context, dir: Option<PathBuf>, forge: Option<Forge>) -> Outcome<(PathBuf, String, Forge)> {
    let target = Target::open(&folder(dir)?)?;
    let top = target.repository()?;
    let forge = forge.map_or_else(|| hosting::forge(context, top), Ok)?;
    Ok((top.to_path_buf(), jj::forge_branch(context, top), forge))
}

fn run(context: &Context, output: Output, forge: Option<Forge>, action: Host) -> Outcome {
    match action {
        Host::Board { dir, open } => overview(context, output, forge, dir, open.as_deref()),
        Host::List { state, search: wanted, dir } => {
            let (top, _, forge) = place(context, dir, forge)?;
            find(output, (&top, forge), state, &wanted)
        }
        Host::Read { reference, dir } => {
            let (top, branch, forge) = place(context, dir, forge)?;
            let found = board::fetch(&top, &branch, forge).map_err(Problem::Refused)?;
            let entry = found.pending.iter().find(|one| one.reference == reference && !one.unread.is_empty());
            let entry = entry.ok_or_else(|| Problem::Refused(trf!("{reference} has nothing unread", reference)))?;
            board::pending::read(&top, forge, entry).map_err(Problem::Fatal)?;
            let told = trf!("Marked {reference} as read", reference);
            output.emit(&json!({ "message": told }), &[told]);
            Ok(())
        }
        Host::Draft { dir } => draft(context, output, forge, dir),
        Host::Create { title, body: given, body_file, base, draft, dir } => {
            let (top, branch, forge) = place(context, dir, forge)?;
            let body = body(&given, body_file.as_deref())?;
            let Opening { branch, base, commit, .. } = remote::opening(context, &top, forge, &branch, base.trim())?;
            remote::refuse_second(&top, forge, &branch)?;
            let change = Change::OpenRequest { title, body, branch, base, commit, draft };
            let session = env::var(SESSION_ENV).ok();
            proposed(output, &tracker::propose(context, &top, forge, change, session.as_deref())?);
            Ok(())
        }
        Host::Send { about, only, session, dir } => {
            let (top, branch, forge) = place(context, dir, forge)?;
            let found = board::fetch(&top, &branch, forge).map_err(Problem::Refused)?;
            let current = found.current.ok_or_else(|| Problem::Refused(tr("This branch has no MR").to_owned()))?;
            let told = feedback::send(context, &top, forge, &current, (about, &only), session.as_deref())?;
            output.emit(&json!({ "message": told }), &[told]);
            Ok(())
        }
        Host::Follow { check: true, .. } => {
            let (told, failure) = watch::check(context)?;
            let line = trn!(told, "Told {told} session" | "Told {told} sessions");
            output.emit(&json!({ "told": told }), &[line]);
            failure.map_or(Ok(()), Err)
        }
        Host::Follow { which, session, dir, stop, .. } => {
            let (top, branch, forge) = place(context, dir, forge)?;
            let session = session.map_or_else(|| topmost(context, &top), Ok)?;
            let told = if stop {
                watch::stop(context, &session)?
            } else {
                let found = pull::view(&top, forge, which.as_deref().unwrap_or(&branch)).map_err(Problem::Refused)?;
                watch::start(context, &top, &found.url, &session)?
            };
            output.emit(&json!({ "message": told, "session": session }), &[told]);
            Ok(())
        }
        Host::CherryPick { reference, dir } => picked(context, output, forge, dir, &reference, Apply::CherryPick),
        Host::Revert { reference, dir } => picked(context, output, forge, dir, &reference, Apply::Revert),
        Host::Request(action) => request::run(context, output, forge, action),
        Host::Latest { dir } => merge_request(context, output, forge, dir),
    }
}

fn picked(
    context: &Context,
    output: Output,
    forge: Option<Forge>,
    dir: Option<PathBuf>,
    reference: &str,
    how: Apply,
) -> Outcome {
    let (top, _, forge) = place(context, dir, forge)?;
    let number = reference.trim_start_matches(['#', '!']).parse();
    let number = number.map_err(|_error| Problem::Refused(tr("Give the number of the MR").to_owned()))?;
    let told = apply::request(&Target::open(&top)?, forge, number, how)?;
    output.emit(&json!({ "message": told }), &[told]);
    Ok(())
}

fn find(output: Output, (top, forge): (&Path, Forge), state: State, wanted: &str) -> Outcome {
    let state = match state {
        State::Open => MrState::Open,
        State::Merged => MrState::Merged,
        State::Closed => MrState::Closed,
    };
    let found = search::search(top, forge, state, wanted).map_err(Problem::Refused)?;
    output.emit(&json!(found), &found.iter().map(line).collect::<Vec<_>>());
    Ok(())
}

/// `top` 最上面的 session
fn topmost(context: &Context, top: &Path) -> Outcome<String> {
    let found = context.store.list()?.into_iter().find(|one| one.directory == top);
    found.map(|one| one.id).ok_or_else(|| Problem::Refused(tr("There is no session in this folder").to_owned()))
}

fn overview(
    context: &Context,
    output: Output,
    forge: Option<Forge>,
    dir: Option<PathBuf>,
    open: Option<&str>,
) -> Outcome {
    let (top, branch, forge) = place(context, dir, forge)?;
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

fn draft(context: &Context, output: Output, forge: Option<Forge>, dir: Option<PathBuf>) -> Outcome {
    let (top, _, forge) = place(context, dir, forge)?;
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

fn merge_request(context: &Context, output: Output, forge: Option<Forge>, dir: Option<PathBuf>) -> Outcome {
    let (top, branch, forge) = place(context, dir, forge)?;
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
