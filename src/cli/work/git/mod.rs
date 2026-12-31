//! `git`：右側欄 Git 分頁的命令。

mod blame;
mod compare;
mod local;
mod restack;

use std::path::PathBuf;
use std::slice;

use am_git::changes;
use clap::Subcommand;
use serde_json::{Value, json};

use super::inspect::target;
use crate::actions::inspect::{self, Overview, Target};
use crate::actions::worktree::jj::{self, Shown};
use crate::actions::worktree::{repository, trace};
use crate::actions::{Context, remote};
use crate::cli::output::Output;
use crate::model::panel::{Command, Panel};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::time::ago;
use am_core::trf;
use am_diff::{Kind, Line};
use am_explorer::git::changes::Status;
use am_explorer::git::history::Commit;
use local::{Branch, Stash};

#[derive(Debug, Subcommand)]
pub enum Git {
    /// How many commits the current branch is ahead of or behind its upstream (↑↓ on the sidebar card; offline)
    Tracking {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Web address of the remote (`--open` opens it in the browser, like the button in the Git tab)
    Remote {
        #[arg(long)]
        open: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    Status {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Diff of a file; the path is relative to the repo root
    Diff {
        path: String,
        #[arg(long)]
        staged: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Stage; everything when no path is given
    Stage {
        paths: Vec<String>,
        /// Only this hunk of one file, numbered from 1 as in `git diff`; repeat for more
        #[arg(long = "hunk")]
        hunks: Vec<usize>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Unstage; everything when no path is given
    Unstage {
        paths: Vec<String>,
        /// Only this hunk of one file, numbered from 1 as in `git diff --staged`; repeat for more
        #[arg(long = "hunk")]
        hunks: Vec<usize>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    Commit {
        /// Required, except with `--amend`
        #[arg(short, long, default_value = "", required_unless_present = "amend", hide_default_value = true)]
        message: String,
        /// Add the staged changes to the last commit instead (and replace its message, with `-m`); refused once it is on the remote
        #[arg(long)]
        amend: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Push the current branch to the branch of the same name on the remote; never forces
    Push {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Pull the current branch; stops at conflicts without resolving them
    Pull {
        /// Finish a rebase that stopped at conflicts, once they are resolved and staged
        #[arg(long = "continue", conflicts_with = "abort")]
        resume: bool,
        /// Give up a merge or rebase that stopped halfway; resolved conflicts are lost
        #[arg(long)]
        abort: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Update what is known about the remote's branches; your branches and files stay as they are
    Fetch {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Local branches
    #[command(subcommand)]
    Branch(Branch),
    /// Put changes aside and bring them back later; shared by all worktrees of the repo
    #[command(subcommand)]
    Stash(Stash),
    /// Throw away unstaged changes; the files as they are now go to the Trash. Without `--yes`, only list them
    Discard {
        /// Files or folders, relative to the repo root
        #[arg(required_unless_present = "all")]
        paths: Vec<String>,
        /// Everything that is not staged
        #[arg(long, conflicts_with = "paths")]
        all: bool,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Take back the last commit and keep its changes staged; refused once it is on the remote. Prints its message
    Undo {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Make a commit that undoes an earlier one. Conflicts stop it halfway: resolve, stage, then `--continue`
    Revert {
        #[arg(required_unless_present_any = ["resume", "abort"])]
        hash: Option<String>,
        /// Continue after the conflicts are resolved and staged
        #[arg(long = "continue", conflicts_with_all = ["hash", "abort"])]
        resume: bool,
        /// Go back to where it was before it started
        #[arg(long, conflicts_with = "hash")]
        abort: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Apply the changes of a commit to the current branch as a new commit. Conflicts stop it halfway: resolve, stage, then `--continue`
    CherryPick {
        #[arg(required_unless_present_any = ["resume", "abort"])]
        hash: Option<String>,
        /// Continue after the conflicts are resolved and staged
        #[arg(long = "continue", conflicts_with_all = ["hash", "abort"])]
        resume: bool,
        /// Go back to where it was before it started
        #[arg(long, conflicts_with = "hash")]
        abort: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Commit history
    Log {
        /// Every local and remote branch with its graph, and where each worktree is
        #[arg(long)]
        all: bool,
        #[arg(short = 'n', long, default_value_t = 50)]
        limit: usize,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// In which session and turn a commit was made (only commits linked while this app ran the session)
    Trace {
        /// A commit hash, branch or other revision
        #[arg(default_value = "HEAD")]
        commit: String,
        /// Open that conversation at that turn in the window
        #[arg(long)]
        open: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Who last changed each line of a file, and in which commit; the path is relative to the repo root
    Blame {
        path: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Commits that touched one file (renames are not followed); the path is relative to the repo root
    History {
        path: String,
        #[arg(short = 'n', long, default_value_t = 50)]
        limit: usize,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// What the current branch changed since it forked from its parent (committed changes only)
    Compare {
        /// Compare with this branch or commit instead of the parent worktree's branch or the default branch
        #[arg(long)]
        with: Option<String>,
        /// Show the changes of this file (relative to the repo root)
        #[arg(long)]
        file: Option<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Rebase the current branch onto the latest commit of its parent (the parent worktree's branch, or the default branch).
    /// Refused when there are uncommitted changes, an agent is working there, or it would conflict
    Restack {
        /// Only show what would happen
        #[arg(long)]
        check: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Message and changes of a commit; `--file` shows only one of its files
    Show {
        hash: String,
        /// Only this file (relative to the repo root)
        #[arg(long)]
        file: Option<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Files touched by a commit
    Files {
        hash: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Let AI write a commit message from the changes (only prints it, does not commit)
    Message {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn print_diff(output: Output, found: &[Line]) {
    let marker = |kind: Kind| match kind {
        Kind::Added => "+",
        Kind::Removed => "-",
        Kind::Context => " ",
        Kind::Note => "",
        Kind::File => "▸ ",
    };
    let lines: Vec<String> = found.iter().map(|line| format!("{}{}", marker(line.kind), line.text)).collect();
    // 第幾段改動（`git stage --hunk` 用的）；段落之前的說明是 null
    let mut hunk = None;
    let value: Vec<Value> = found
        .iter()
        .map(|line| {
            match line.kind {
                Kind::File => hunk = None,
                Kind::Note if line.text.starts_with("@@ ") => hunk = Some(hunk.unwrap_or(0_usize).saturating_add(1)),
                Kind::Added | Kind::Removed | Kind::Context | Kind::Note => {}
            }
            let kind = marker(line.kind).trim();
            json!({ "old": line.old, "new": line.new, "kind": kind, "text": line.text, "hunk": hunk })
        })
        .collect();
    output.emit(&Value::Array(value), &lines);
}

fn tracking(output: Output, dir: Option<PathBuf>) -> Outcome {
    let target = target(dir)?;
    let top = target.repository()?;
    let branch = changes::branch(top);
    let found = am_git::tracking(top)?.get(&branch).copied();
    let value = json!({ "branch": branch, "ahead": found.map(|one| one.ahead), "behind": found.map(|one| one.behind) });
    let line = found.map_or_else(
        || trf!("{branch}: no upstream", branch),
        |one| trf!("{branch}: {ahead} ahead, {behind} behind", branch, ahead = one.ahead, behind = one.behind),
    );
    output.emit(&value, &[line]);
    Ok(())
}

fn show(output: Output, target: &Target, hash: &str, file: Option<&str>) -> Outcome {
    let found = match file {
        Some(file) => inspect::show_file(target, hash, file)?,
        None => inspect::show(target, hash)?,
    };
    print_diff(output, &found);
    Ok(())
}

fn commit_files(output: Output, target: &Target, hash: &str) -> Outcome {
    let found = inspect::commit_files(target, hash)?;
    let value: Vec<Value> = found
        .iter()
        .map(|one| json!({ "path": one.path, "original": one.original, "status": one.status.name() }))
        .collect();
    let lines: Vec<String> = found.iter().map(|one| format!("{}  {}", one.status.letter(), one.path)).collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

fn status(output: Output, overview: &Overview, jj: Option<&Shown>) {
    let changes: Vec<Value> = overview
        .changes
        .iter()
        .map(|change| {
            json!({ "path": change.path, "original": change.original,
                    "staged": change.staged.map(Status::name), "unstaged": change.unstaged.map(Status::name) })
        })
        .collect();
    let branch = match jj {
        Some(shown) if !shown.branch.is_empty() => format!("{} · {}", shown.branch, shown.note),
        Some(shown) => shown.note.clone(),
        None => overview.branch.clone(),
    };
    let mut lines = vec![trf!("Branch: {branch}", branch)];
    lines.extend(overview.changes.iter().map(|change| {
        let letter = |status: Option<Status>| status.map_or(" ", Status::letter);
        format!("{}{} {}", letter(change.staged), letter(change.unstaged), change.path)
    }));
    let mut value = json!({ "branch": overview.branch, "changes": changes });
    if let (Some(shown), Some(object)) = (jj, value.as_object_mut()) {
        let head = shown.head.as_ref();
        let found = json!({ "bookmarks": head.map(|one| &one.bookmarks), "change": head.map(|one| &one.change) });
        object.insert("jj".to_owned(), found);
    }
    output.emit(&value, &lines);
}

fn commit_line(short: &str, subject: &str, author: &str, when: &str) -> String {
    trf!("{short}  {subject}  ({author}, {when})", short, subject, author, when)
}

fn log(output: Output, target: &Target, limit: usize) -> Outcome {
    print_commits(output, &inspect::log(target, limit)?);
    Ok(())
}

fn print_commits(output: Output, found: &[Commit]) {
    let value: Vec<Value> = found
        .iter()
        .map(|one| {
            json!({ "hash": one.hash, "author": one.author, "at": one.at, "when": ago(one.at), "refs": one.refs,
                            "subject": one.subject })
        })
        .collect();
    let lines: Vec<String> =
        found.iter().map(|one| commit_line(&one.short, &one.subject, &one.author, &ago(one.at))).collect();
    output.emit(&Value::Array(value), &lines);
}

fn traced(context: &Context, output: Output, here: &Target, commit: &str, open: bool) -> Outcome {
    let top = here.repository()?;
    if am_git::commit_of(top, commit).is_none() {
        return Err(Problem::Refused(trf!("There is no commit {commit}", commit)));
    }
    let Some(made) = trace::lookup(context, top, commit) else {
        if open {
            return Err(Problem::Refused(tr("No turn is recorded for this commit").to_owned()));
        }
        output.emit(&Value::Null, &[tr("No turn is recorded for this commit").to_owned()]);
        return Ok(());
    };
    if open {
        if made.title.is_none() {
            return Err(Problem::Refused(tr("That session has been removed").to_owned()));
        }
        let wanted = Command::Chat { session: made.session.clone(), turn: made.turn };
        Panel::new(&context.local.state()).send(&wanted)?;
    }
    let value = json!({ "session": made.session, "turn": made.turn, "title": made.title,
                        "removed": made.title.is_none(), "rewritten": made.rewritten });
    output.emit(&value, &[format!("{}  {}", made.label(), made.session)]);
    Ok(())
}

fn say(output: Output, message: String) {
    output.emit(&json!({ "message": message }), &[message]);
}

/// `git revert`、`git cherry-pick`：開始一個，或接著做、放棄停在一半的
fn applied(
    output: Output,
    here: &Target,
    (hash, resume, abort): (Option<String>, bool, bool),
    start: fn(&Target, &str) -> Outcome<String>,
) -> Outcome {
    let told = if resume {
        remote::resume(here)?
    } else if abort {
        remote::abort(here)?
    } else {
        start(here, hash.as_deref().unwrap_or_default())?
    };
    say(output, told);
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Git) -> Outcome {
    match action {
        Git::Status { dir } => {
            let here = target(dir)?;
            let overview = inspect::status(&here)?;
            let shown = here.top.as_deref().and_then(|top| jj::shown(context, top));
            status(output, &overview, shown.as_ref());
        }
        Git::Diff { path, staged, dir } => print_diff(output, &inspect::diff(&target(dir)?, &path, staged)?),
        Git::Stage { paths, hunks, dir } => local::stage(&target(dir)?, &paths, false, &hunks)?,
        Git::Unstage { paths, hunks, dir } => local::stage(&target(dir)?, &paths, true, &hunks)?,
        Git::Commit { message, amend, dir } => {
            let here = target(dir)?;
            let printed = if amend { repository::amend(&here, &message)? } else { inspect::commit(&here, &message)? };
            output.emit(&json!({ "output": printed }), &[printed.trim_end().to_owned()]);
        }
        Git::Push { dir } => say(output, remote::push(&target(dir)?)?),
        Git::Pull { resume: true, dir, .. } => say(output, remote::resume(&target(dir)?)?),
        Git::Pull { abort: true, dir, .. } => say(output, remote::abort(&target(dir)?)?),
        Git::Pull { dir, .. } => say(output, remote::pull(&target(dir)?)?),
        Git::Fetch { dir } => say(output, remote::fetch(&target(dir)?)?),
        Git::Branch(action) => local::branch(context, output, action)?,
        Git::Stash(action) => local::stash(output, action)?,
        Git::Discard { paths, yes, dir, .. } => local::discard(context, output, &target(dir)?, &paths, yes)?,
        Git::Undo { dir } => say(output, repository::undo(&target(dir)?)?),
        Git::Revert { hash, resume, abort, dir } => {
            applied(output, &target(dir)?, (hash, resume, abort), repository::revert)?;
        }
        Git::CherryPick { hash, resume, abort, dir } => {
            applied(output, &target(dir)?, (hash, resume, abort), repository::cherry_pick)?;
        }
        Git::Log { all: true, limit, dir } => local::graph(output, &target(dir)?, limit)?,
        Git::Log { limit, dir, .. } => log(output, &target(dir)?, limit)?,
        Git::Trace { commit, open, dir } => traced(context, output, &target(dir)?, &commit, open)?,
        Git::Blame { path, dir } => blame::lines(output, &target(dir)?, &path)?,
        Git::History { path, limit, dir } => blame::history(output, &target(dir)?, &path, limit)?,
        Git::Show { hash, file, dir } => show(output, &target(dir)?, &hash, file.as_deref())?,
        Git::Files { hash, dir } => commit_files(output, &target(dir)?, &hash)?,
        Git::Tracking { dir } => tracking(output, dir)?,
        Git::Compare { with, file, dir } => {
            compare::run(context, output, &target(dir)?, with.as_deref(), file.as_deref())?;
        }
        Git::Restack { check, dir } => restack::run(context, output, &target(dir)?, check)?,
        Git::Remote { open, dir } => {
            let url = inspect::remote(&target(dir)?)?;
            if open {
                inspect::open_url(&url)?;
            }
            output.emit(&json!({ "url": url }), slice::from_ref(&url));
        }
        Git::Message { dir } => {
            let message = inspect::message(context, &target(dir)?)?;
            output.emit(&json!({ "message": message }), slice::from_ref(&message));
        }
    }
    Ok(())
}
