//! 一個 MR 的命令，跟中間欄的 MR 頁同一份資料。改網站的只提出核可卡片：agent 也能跑這些命令。

use std::env;
use std::path::{Path, PathBuf};

use clap::Subcommand;
use serde_json::json;

use super::place;
use super::place::proposed;
use crate::actions::Context;
use crate::actions::remote::tracker::{self, Act, Change};
use crate::actions::session::SESSION_ENV;
use crate::cli::output::Output;
use crate::cli::work::approval::body;
use crate::model::approval::edit::Edit;
use crate::model::approval::kind::MergeWay;
use crate::model::panel::Command;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::address::Address;
use am_forge::pull;
use am_forge::pull::detail::{self, Detail};
use am_forge::pull::talk::Talk;

#[derive(Debug, Subcommand)]
pub enum Request {
    /// Everything about an MR (the page in the middle): description, labels, people, reviewers, checks, conversations
    /// and what it still takes to merge it
    View {
        /// The MR (`12`, an address or a branch); the one of the current branch when omitted
        which: Option<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Propose a comment on an MR; nothing is sent until the user approves it in Approvals
    Comment {
        /// The MR (`12`, an address or a branch)
        which: String,
        /// Contents (markdown)
        #[arg(long, default_value = "")]
        body: String,
        /// Read the contents from a file; `-` is stdin
        #[arg(long, conflicts_with = "body")]
        body_file: Option<PathBuf>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Propose a reply in a conversation of an MR; nothing is sent until the user approves it in Approvals
    Reply {
        /// The MR (`12`, an address or a branch)
        which: String,
        /// The conversation (`view` lists them)
        thread: String,
        /// Contents (markdown)
        #[arg(long, default_value = "")]
        body: String,
        /// Read the contents from a file; `-` is stdin
        #[arg(long, conflicts_with = "body")]
        body_file: Option<PathBuf>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Propose resolving a conversation of an MR
    Resolve {
        /// The MR (`12`, an address or a branch)
        which: String,
        /// The conversation (`view` lists them)
        thread: String,
        /// Open it again
        #[arg(long)]
        undo: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Propose changing an MR: its title, description, draft state, labels, assignees, reviewers or milestone; only
    /// what you name is changed, after the user approves it in Approvals
    Edit(Box<Editing>),
    /// Propose bringing the new commits of the target branch into the branch of an MR (a rebase on GitLab)
    UpdateBranch {
        /// The MR (`12`, an address or a branch)
        which: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Propose letting the website merge an MR by itself once everything it requires has passed; refused when there is
    /// nothing to wait for
    AutoMerge {
        /// The MR (`12`, an address or a branch)
        which: String,
        /// How to merge; the repo's usual merge commit when omitted
        #[arg(long, value_enum)]
        merge_method: Option<MergeWay>,
        /// GitLab only: delete the branch on the website after merging (on GitHub the repo decides)
        #[arg(long, conflicts_with = "keep_branch")]
        delete_branch: bool,
        /// GitLab only: keep the branch after merging
        #[arg(long)]
        keep_branch: bool,
        /// Cancel it instead; the MR stays open
        #[arg(long, conflicts_with_all = ["merge_method", "delete_branch", "keep_branch"])]
        undo: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Propose closing an MR without merging it
    Close {
        /// The MR (`12`, an address or a branch)
        which: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Propose reopening an MR
    Reopen {
        /// The MR (`12`, an address or a branch)
        which: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

#[derive(Debug, clap::Args)]
pub struct Editing {
    /// The MR (`12`, an address or a branch)
    which: String,
    #[arg(long)]
    title: Option<String>,
    /// New description (markdown)
    #[arg(long)]
    body: Option<String>,
    /// Read the new description from a file; `-` is stdin
    #[arg(long, conflicts_with = "body")]
    body_file: Option<PathBuf>,
    /// Turn it back into a draft
    #[arg(long)]
    draft: bool,
    /// Mark it as ready for review
    #[arg(long, conflicts_with = "draft")]
    ready: bool,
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
    /// User name to ask for a review; also asks again (repeatable)
    #[arg(long)]
    add_reviewer: Vec<String>,
    /// User name not to ask for a review any more (repeatable)
    #[arg(long)]
    remove_reviewer: Vec<String>,
    /// Name of the milestone to move it to
    #[arg(long)]
    milestone: Option<String>,
    /// Remove it from its milestone
    #[arg(long, conflicts_with = "milestone")]
    no_milestone: bool,
    #[arg(long)]
    dir: Option<PathBuf>,
}

impl Request {
    /// 會改網站的：只提出核可卡片
    pub const fn proposes(&self) -> bool {
        !matches!(self, Self::View { .. })
    }
}

/// 一串留言：在哪裡、代號、每一則
fn conversation(talk: &Talk) -> Vec<String> {
    let id = if talk.thread.is_empty() { &talk.reply } else { &talk.thread };
    let state = match (talk.thread.is_empty(), talk.resolved) {
        (true, _) => String::new(),
        (false, true) => trf!("resolved ({id})", id),
        (false, false) => trf!("open ({id})", id),
    };
    let mut lines = vec![String::new(), format!("── {} {state}", talk.comment.place()).trim_end().to_owned()];
    for one in &talk.comment.notes {
        lines.push(format!("{}: {}", one.author, one.body));
    }
    lines
}

fn lines(one: &Detail) -> Vec<String> {
    let mut lines = vec![
        format!("{} {}  {}  {}", one.reference(), one.title, one.state.label(), one.url),
        trf!("{author}: {branch} → {base}", author = one.author, branch = one.branch, base = one.base),
    ];
    let named = [
        (tr("Labels"), one.labels.clone()),
        (tr("Assignees"), one.assignees.clone()),
        (tr("Reviewers"), one.reviewers.iter().map(|who| format!("{} ({})", who.name, who.opinion.label())).collect()),
        (tr("Milestone"), Some(one.milestone.clone()).filter(|name| !name.is_empty()).into_iter().collect()),
    ];
    lines.extend(
        named
            .into_iter()
            .filter(|(_, names): &(_, Vec<String>)| !names.is_empty())
            .map(|(title, names)| format!("{title}: {}", names.join(tr(", ")))),
    );
    lines.extend(one.waiting().map(str::to_owned));
    lines.extend(one.facts.iter().map(|fact| fact.text.clone()));
    lines.extend(one.lag().map(str::to_owned));
    lines.extend(one.checks.iter().map(|check| format!("  {}  {}  {}", check.state, check.name, check.url)));
    lines.extend(
        one.closes
            .iter()
            .map(|issue| trf!("    closes {reference} {title}", reference = issue.reference, title = issue.title)),
    );
    lines.extend([String::new(), one.body.clone()]);
    lines.extend(one.talks.iter().flat_map(conversation));
    lines.extend(one.problems.iter().cloned());
    lines
}

/// 哪一個 MR；號碼與分支要先問網站它在哪個 repo（從 fork 開的是上游的）
fn address(top: &Path, forge: Forge, which: &str) -> Outcome<Address> {
    Address::parse(which).map_or_else(
        || {
            pull::view(top, forge, which.trim_start_matches(['#', '!']))
                .map(|one| one.address)
                .map_err(Problem::Refused)
        },
        Ok,
    )
}

/// 叫視窗打開哪一個；沒說是目前分支的
pub fn locate(context: &Context, dir: Option<PathBuf>, which: Option<&str>) -> Outcome<Command> {
    let (directory, branch, forge) = place(context, dir, None)?;
    let which = which.unwrap_or(&branch);
    if Address::parse(which).is_some() {
        return Ok(Command::Request { directory, url: which.to_owned() });
    }
    let found = pull::view(&directory, forge, which.trim_start_matches(['#', '!'])).map_err(Problem::Refused)?;
    Ok(Command::Request { directory, url: found.url })
}

fn thread<'detail>(one: &'detail Detail, id: &str) -> Outcome<&'detail Talk> {
    let found = one.talks.iter().find(|talk| !id.is_empty() && (talk.thread == id || talk.reply == id));
    found.ok_or_else(|| Problem::Refused(trf!("There is no conversation “{id}” on this MR; see `mr view`", id)))
}

fn change(one: &Detail, asked: Editing) -> Outcome<Act> {
    if asked.milestone.as_ref().is_some_and(|name| name.trim().is_empty()) {
        return Err(Problem::Refused(tr("Use --no-milestone to remove it from its milestone").to_owned()));
    }
    let body = match (&asked.body, &asked.body_file) {
        (None, None) => None,
        (given, file) => Some(body(given.as_deref().unwrap_or_default(), file.as_deref())?),
    };
    let edit = Edit {
        add_labels: asked.add_label,
        remove_labels: asked.remove_label,
        assign: asked.add_assignee,
        unassign: asked.remove_assignee,
        milestone: asked.milestone.or_else(|| asked.no_milestone.then(String::new)),
        add_reviewers: asked.add_reviewer,
        remove_reviewers: asked.remove_reviewer,
        title: asked.title,
        describe: body.is_some(),
        draft: if asked.draft { Some(true) } else { asked.ready.then_some(false) },
    };
    let before = if body.is_some() { one.body.clone() } else { String::new() };
    Ok(Act::Edit { edit, body: body.unwrap_or_default(), before })
}

pub fn run(context: &Context, output: Output, forge: Option<Forge>, action: Request) -> Outcome {
    let (which, dir) = match &action {
        Request::View { which, dir } => (which.clone(), dir),
        Request::Edit(asked) => (Some(asked.which.clone()), &asked.dir),
        Request::Comment { which, dir, .. }
        | Request::Reply { which, dir, .. }
        | Request::Resolve { which, dir, .. }
        | Request::AutoMerge { which, dir, .. }
        | Request::UpdateBranch { which, dir }
        | Request::Close { which, dir }
        | Request::Reopen { which, dir } => (Some(which.clone()), dir),
    };
    let (top, branch, forge) = place(context, dir.clone(), forge)?;
    let place_of = address(&top, forge, which.as_deref().unwrap_or(&branch))?;
    let one = detail::detail(&top, &place_of).map_err(Problem::Refused)?;
    let act = match action {
        Request::View { .. } => {
            output.emit(&json!(one), &lines(&one));
            return Ok(());
        }
        Request::Comment { body: given, body_file, .. } => Act::Comment { body: body(&given, body_file.as_deref())? },
        Request::Reply { thread: id, body: given, body_file, .. } => {
            let talk = thread(&one, &id)?;
            Act::Reply { thread: talk.reply.clone(), about: talk.about(), body: body(&given, body_file.as_deref())? }
        }
        Request::Resolve { thread: id, undo, .. } => {
            let talk = thread(&one, &id)?;
            Act::Resolve { thread: talk.thread.clone(), about: talk.about(), done: !undo }
        }
        Request::Edit(asked) => change(&one, *asked)?,
        Request::AutoMerge { undo: true, .. } => Act::CancelAutoMerge,
        Request::AutoMerge { merge_method: way, delete_branch, keep_branch, .. } => {
            let delete = if delete_branch { Some(true) } else { keep_branch.then_some(false) };
            Act::AutoMerge { commit: one.head.clone(), way, delete }
        }
        Request::UpdateBranch { .. } => Act::Update { commit: one.head.clone() },
        Request::Close { .. } => Act::Close { comment: String::new() },
        Request::Reopen { .. } => Act::Reopen,
    };
    // 網址指到的可能是另一家
    let site = one.address.forge;
    let change = Change::Request { address: one.address, title: one.title, act };
    let session = env::var(SESSION_ENV).ok();
    proposed(output, &tracker::propose(context, &top, site, change, session.as_deref())?);
    Ok(())
}
