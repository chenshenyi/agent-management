//! `git branch`、`git stash`、`git discard` 與 `git log --all`。

use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use super::super::inspect::target;
use super::{commit_line, say};
use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::actions::worktree::{discard, hunks, repository};
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::time::ago;
use am_explorer::git::changes::Status;
use am_explorer::git::graph::{Kind, Label, Row};
use am_git::{Track, branches, stash};

#[derive(Debug, Subcommand)]
pub enum Branch {
    /// Local branches, the ones worked on last first, and the ones that are only on the remote
    List {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Switch to a branch; `origin/name` follows one that is only on the remote
    Switch {
        name: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Make a branch and switch to it
    Create {
        name: String,
        /// Start from this commit or branch instead of the current commit
        #[arg(long)]
        from: Option<String>,
        /// Do not switch to it
        #[arg(long)]
        stay: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Rename a local branch; the remote keeps the old name
    Rename {
        name: String,
        new_name: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Merge a branch into the current one; stops at conflicts without resolving them
    Merge {
        name: String,
        /// Only say whether it would conflict; merge nothing
        #[arg(long)]
        check: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Delete a local branch; its last commit is printed, so it can be made again
    Delete {
        name: String,
        /// Even if it has not been merged into the default branch
        #[arg(long)]
        force: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum Stash {
    /// The newest first
    List {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Put all changes aside, untracked files too
    Save {
        #[arg(short, long, default_value = "")]
        message: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Bring one back (its hash from `list`) and remove it from the list
    Pop {
        hash: String,
        /// Keep it in the list
        #[arg(long)]
        keep: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Remove one from the list without bringing it back
    Drop {
        hash: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn list_branches(output: Output, target: &Target) -> Outcome {
    let top = target.repository()?;
    let (local, remote) = (branches::list(top)?, branches::remote_only(top)?);
    let value: Vec<Value> = local
        .iter()
        .map(|one| {
            json!({ "name": one.name, "commit": one.tip, "at": one.at, "when": ago(one.at), "worktree": one.worktree,
                    "current": one.worktree.as_deref() == Some(top),
                    "ahead": one.track.map(|track| track.ahead), "behind": one.track.map(|track| track.behind) })
        })
        .collect();
    let mut lines: Vec<String> = local
        .iter()
        .map(|one| {
            let mark = match &one.worktree {
                Some(place) if place == top => "*",
                Some(_) => "+",
                None => " ",
            };
            let track = one.track.map_or_default(Track::label);
            format!("{mark} {}  {}  {track}", one.name, ago(one.at)).trim_end().to_owned()
        })
        .collect();
    lines.extend(remote.iter().map(|name| format!("  {name}")));
    output.emit(&json!({ "local": value, "remote": remote }), &lines);
    Ok(())
}

pub(super) fn branch(context: &Context, output: Output, action: Branch) -> Outcome {
    let said = match action {
        Branch::List { dir } => return list_branches(output, &target(dir)?),
        Branch::Switch { name, dir } => repository::switch(&target(dir)?, &name)?,
        Branch::Create { name, from, stay, dir } => repository::create(&target(dir)?, &name, from.as_deref(), stay)?,
        Branch::Rename { name, new_name, dir } => repository::rename(context, &target(dir)?, &name, &new_name)?,
        Branch::Merge { name, check: true, dir } => return super::compare::check(output, &target(dir)?, &name),
        Branch::Merge { name, dir, .. } => repository::merge(&target(dir)?, &name)?,
        Branch::Delete { name, force, dir } => repository::delete(&target(dir)?, &name, force)?,
    };
    say(output, said);
    Ok(())
}

pub(super) fn stash(output: Output, action: Stash) -> Outcome {
    let said = match action {
        Stash::List { dir } => {
            let found = stash::list(target(dir)?.repository()?)?;
            let value: Vec<Value> = found
                .iter()
                .map(|one| json!({ "hash": one.hash, "at": one.at, "when": ago(one.at), "message": one.message }))
                .collect();
            let lines: Vec<String> = found
                .iter()
                .map(|one| format!("{}  {}  ({})", one.hash.get(..10).unwrap_or(&one.hash), one.message, ago(one.at)))
                .collect();
            output.emit(&Value::Array(value), &lines);
            return Ok(());
        }
        Stash::Save { message, dir } => repository::stash(&target(dir)?, &message)?,
        Stash::Pop { hash, keep, dir } => {
            let here = target(dir)?;
            repository::unstash(&here, &whole(&here, &hash)?, keep)?
        }
        Stash::Drop { hash, dir } => {
            let here = target(dir)?;
            repository::drop_stash(&here, &whole(&here, &hash)?)?
        }
    };
    say(output, said);
    Ok(())
}

/// 清單印的是短的 hash
fn whole(target: &Target, hash: &str) -> Outcome<String> {
    let gone = || Problem::Refused(tr("This stash is not there any more").to_owned());
    let found = stash::list(target.repository()?)?;
    let mut matching = found.into_iter().filter(|one| hash.len() >= 4 && one.hash.starts_with(hash));
    match (matching.next(), matching.next()) {
        (Some(one), None) => Ok(one.hash),
        _ => Err(gone()),
    }
}

/// 暫存或取消暫存：整個檔案，或一個檔案裡的幾段
pub(super) fn stage(target: &Target, paths: &[String], unstage: bool, numbers: &[usize]) -> Outcome {
    if numbers.is_empty() {
        return if unstage { inspect::unstage(target, paths) } else { inspect::stage(target, paths) };
    }
    let [path] = paths else {
        return Err(Problem::Refused(tr("--hunk needs exactly one file").to_owned()));
    };
    hunks::apply(target, path, unstage, numbers, None)
}

/// 跟視窗按下「捨棄」之前的確認同一份清單：先印出來，帶 `--yes` 才做
pub(super) fn discard(context: &Context, output: Output, target: &Target, paths: &[String], yes: bool) -> Outcome {
    let files = discard::preview(target, paths)?;
    if yes {
        say(output, discard::discard(context, target, &files)?);
        return Ok(());
    }
    let value: Vec<Value> =
        files.iter().map(|one| json!({ "path": one.path, "status": one.unstaged.map(Status::name) })).collect();
    let lines: Vec<String> =
        files.iter().map(|one| format!("{} {}", one.unstaged.map_or("", Status::letter), one.path)).collect();
    output.emit(&Value::Array(value), &lines);
    Err(Problem::Refused(tr("Nothing discarded yet; add --yes to discard these").to_owned()))
}

const fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Here => "current_worktree",
        Kind::Worktree => "worktree",
        Kind::Branch => "branch",
        Kind::Remote => "remote",
    }
}

/// 文字版的線圖：`*` 是這個 commit 那一條，`|` 是穿過去的
fn lanes(row: &Row, width: usize) -> String {
    let passing = |index| row.edges.iter().any(|one| one.from == index || one.to == index);
    (0..width)
        .map(|index| {
            if index == row.column {
                "* "
            } else if passing(index) {
                "| "
            } else {
                "  "
            }
        })
        .collect()
}

fn marks(labels: &[Label]) -> String {
    let texts: Vec<String> = labels.iter().map(Label::text).collect();
    if texts.is_empty() { String::new() } else { format!("({}) ", texts.join(", ")) }
}

pub(super) fn graph(output: Output, target: &Target, limit: usize) -> Outcome {
    let found = repository::graph(target, limit)?;
    let width = found.rows.iter().map(Row::width).max().unwrap_or_default();
    let each = || found.commits.iter().zip(&found.rows).zip(&found.labels);
    let value: Vec<Value> = each()
        .map(|((commit, row), labels)| {
            let labels: Vec<Value> = labels
                .iter()
                .map(|one| json!({ "kind": kind_name(one.kind), "branch": one.branch, "folder": one.folder }))
                .collect();
            json!({ "hash": commit.hash, "parents": commit.parents, "author": commit.author, "at": commit.at, "when": ago(commit.at),
                    "subject": commit.subject, "column": row.column, "labels": labels,
                    "in_current_branch": found.current.contains(&commit.hash) })
        })
        .collect();
    let lines: Vec<String> = each()
        .map(|((commit, row), labels)| {
            let about = commit_line(&commit.short, &commit.subject, &commit.author, &ago(commit.at));
            format!("{}{}{about}", lanes(row, width), marks(labels))
        })
        .collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}
