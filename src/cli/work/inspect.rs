//! 檔案、搜尋與 git 的命令。

use am_git::changes;
use std::collections::BTreeSet;
use std::env;
use std::path::PathBuf;
use std::slice;
use std::sync::atomic::AtomicBool;

use clap::{Args, Subcommand};
use serde_json::{Value, json};

use crate::actions::inspect::{self, Overview, Target, View};
use crate::actions::{Context, remote};
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_diff::{Kind, Line};
use am_explorer::git::changes::Status;
use am_explorer::replace::Scope;
use am_explorer::search::{self, Query};

#[derive(Debug, Args)]
pub struct Files {
    /// Folder; the current one when omitted
    dir: Option<PathBuf>,
    /// Only what has changed
    #[arg(long)]
    changed: bool,
    /// Only paths containing this text
    #[arg(long, default_value = "")]
    filter: String,
    /// Expand this subfolder (repeatable)
    #[arg(long)]
    expand: Vec<String>,
}

#[expect(clippy::struct_excessive_bools, reason = "命令列的旗標，一個旗標一個欄位")]
#[derive(Debug, Args)]
pub struct Search {
    pattern: String,
    /// Folder; the current one when omitted
    #[arg(long)]
    dir: Option<PathBuf>,
    #[arg(long)]
    regex: bool,
    #[arg(long)]
    case_sensitive: bool,
    /// Only paths that match (repeatable)
    #[arg(long)]
    include: Vec<String>,
    /// Leave out paths that match (repeatable)
    #[arg(long)]
    exclude: Vec<String>,
    /// Replace matches with this text (only a preview without --apply)
    #[arg(long)]
    replace: Option<String>,
    /// Really rewrite the files
    #[arg(long, requires = "replace")]
    apply: bool,
    /// Replace only the first match
    #[arg(long, requires = "replace")]
    first: bool,
    /// Replace only in this file (relative to the searched folder)
    #[arg(long, requires = "replace")]
    file: Option<String>,
}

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
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Unstage; everything when no path is given
    Unstage {
        paths: Vec<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    Commit {
        #[arg(short, long)]
        message: String,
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
    /// Commit history
    Log {
        #[arg(short = 'n', long, default_value_t = 50)]
        limit: usize,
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
    let value: Vec<Value> = found
        .iter()
        .map(|line| json!({ "old": line.old, "new": line.new, "kind": marker(line.kind).trim(), "text": line.text }))
        .collect();
    output.emit(&Value::Array(value), &lines);
}

fn target(dir: Option<PathBuf>) -> Outcome<Target> {
    let current = || {
        env::current_dir().map_err(|error| Problem::Fatal(trf!("Could not read the current folder: {error}", error)))
    };
    Target::open(&dir.map_or_else(current, Ok)?)
}

fn tracking(output: Output, dir: Option<PathBuf>) -> Outcome {
    let target = target(dir)?;
    let top = target.top.ok_or_else(|| Problem::Refused(tr("This is not a git repo").to_owned()))?;
    let branch = changes::branch(&top);
    let found = am_git::tracking(&top)?.get(&branch).copied();
    let value = json!({ "branch": branch, "ahead": found.map(|one| one.ahead), "behind": found.map(|one| one.behind) });
    let line = found.map_or_else(
        || trf!("{branch}: no upstream", branch),
        |one| trf!("{branch}: {ahead} ahead, {behind} behind", branch, ahead = one.ahead, behind = one.behind),
    );
    output.emit(&value, &[line]);
    Ok(())
}

#[derive(Debug, Subcommand)]
pub enum Look {
    /// File tree and git status
    Files(Files),
    /// Search the contents of files in a folder
    Search(Search),
}

pub fn look(output: Output, action: Look) -> Outcome {
    match action {
        Look::Files(args) => files(output, args),
        Look::Search(args) => search(output, args),
    }
}

fn files(output: Output, args: Files) -> Outcome {
    let view = View {
        expanded: args.expand.into_iter().collect::<BTreeSet<_>>(),
        changed_only: args.changed,
        filter: args.filter,
    };
    let (entries, truncated) = inspect::files(&target(args.dir)?, &view)?;
    let value: Vec<Value> = entries
        .iter()
        .map(|entry| {
            json!({ "path": entry.path, "depth": entry.depth, "directory": entry.directory,
                    "status": entry.status.map(Status::name) })
        })
        .collect();
    let mut lines: Vec<String> = entries
        .iter()
        .map(|entry| {
            let slash = if entry.directory { "/" } else { "" };
            let letter = entry.status.map_or("", Status::letter);
            format!("{}{}{slash}  {letter}", "  ".repeat(entry.depth), entry.name).trim_end().to_owned()
        })
        .collect();
    if truncated {
        lines.push(tr("…too many, only the first ones are listed").to_owned());
    }
    output.emit(&json!({ "entries": value, "truncated": truncated }), &lines);
    Ok(())
}

fn search(output: Output, args: Search) -> Outcome {
    let query = Query {
        pattern: args.pattern,
        regex: args.regex,
        case_sensitive: args.case_sensitive,
        include: args.include,
        exclude: args.exclude,
        replacement: args.replace,
    };
    let target = target(args.dir)?;
    if query.replacement.is_some() {
        let scope = Scope { only: args.file.as_deref(), first: args.first };
        return replace(output, &target, &query, scope, args.apply);
    }
    let directory = target.directory;
    let mut lines = Vec::new();
    let mut files = Vec::new();
    let summary = search::search(&directory, &query, &AtomicBool::new(false), |file| {
        for one in &file.matches {
            lines.push(format!("{}:{}: {}{}{}", file.path, one.line, one.before, one.found, one.after));
        }
        let matches: Vec<Value> = file
            .matches
            .iter()
            .map(|one| json!({ "line": one.line, "before": one.before, "found": one.found, "after": one.after }))
            .collect();
        files.push(json!({ "path": file.path, "matches": matches }));
    })
    .map_err(Problem::Refused)?;
    if summary.truncated {
        lines.push(tr("…too many, only the first ones are listed").to_owned());
    }
    output.emit(&json!({ "files": files, "truncated": summary.truncated }), &lines);
    Ok(())
}

fn replace(output: Output, target: &Target, query: &Query, scope: Scope<'_>, apply: bool) -> Outcome {
    let done = inspect::replace(target, query, scope, None, apply)?;
    let files: Vec<Value> = done.files.iter().map(|file| json!({ "path": file.path, "count": file.count })).collect();
    let mut lines: Vec<String> = done
        .files
        .iter()
        .map(|file| trn!(count = file.count, "{path}  {count} match" | "{path}  {count} matches", path = file.path))
        .collect();
    lines.extend(done.skipped.iter().map(|path| trf!("Skipped (not UTF-8): {path}", path)));
    let verb = if apply { tr("Replaced") } else { tr(" (preview; add --apply to do it)") };
    lines.push(trn!(total = done.total(), "{verb} {total} match" | "{verb} {total} matches", verb));
    let value = json!({ "files": files, "skipped": done.skipped, "total": done.total(), "applied": apply });
    output.emit(&value, &lines);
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

fn status(output: Output, overview: &Overview) {
    let changes: Vec<Value> = overview
        .changes
        .iter()
        .map(|change| {
            json!({ "path": change.path, "original": change.original,
                    "staged": change.staged.map(Status::name), "unstaged": change.unstaged.map(Status::name) })
        })
        .collect();
    let mut lines = vec![trf!("Branch: {branch}", branch = overview.branch)];
    lines.extend(overview.changes.iter().map(|change| {
        let letter = |status: Option<Status>| status.map_or(" ", Status::letter);
        format!("{}{} {}", letter(change.staged), letter(change.unstaged), change.path)
    }));
    output.emit(&json!({ "branch": overview.branch, "changes": changes }), &lines);
}

fn say(output: Output, message: String) {
    output.emit(&json!({ "message": message }), &[message]);
}

pub fn git(context: &Context, output: Output, action: Git) -> Outcome {
    match action {
        Git::Status { dir } => status(output, &inspect::status(&target(dir)?)?),
        Git::Diff { path, staged, dir } => print_diff(output, &inspect::diff(&target(dir)?, &path, staged)?),
        Git::Stage { paths, dir } => inspect::stage(&target(dir)?, &paths)?,
        Git::Unstage { paths, dir } => inspect::unstage(&target(dir)?, &paths)?,
        Git::Commit { message, dir } => {
            let printed = inspect::commit(&target(dir)?, &message)?;
            output.emit(&json!({ "output": printed }), &[printed.trim_end().to_owned()]);
        }
        Git::Push { dir } => say(output, remote::push(&target(dir)?)?),
        Git::Pull { resume: true, dir, .. } => say(output, remote::resume(&target(dir)?)?),
        Git::Pull { abort: true, dir, .. } => say(output, remote::abort(&target(dir)?)?),
        Git::Pull { dir, .. } => say(output, remote::pull(&target(dir)?)?),
        Git::Log { limit, dir } => {
            let found = inspect::log(&target(dir)?, limit)?;
            let value: Vec<Value> = found
                .iter()
                .map(|one| {
                    json!({ "hash": one.hash, "author": one.author, "when": one.when, "refs": one.refs,
                            "subject": one.subject })
                })
                .collect();
            let lines: Vec<String> = found
                .iter()
                .map(|one| {
                    trf!(
                        "{short}  {subject}  ({author}, {when})",
                        short = one.short,
                        subject = one.subject,
                        author = one.author,
                        when = one.when
                    )
                })
                .collect();
            output.emit(&Value::Array(value), &lines);
        }
        Git::Show { hash, file, dir } => show(output, &target(dir)?, &hash, file.as_deref())?,
        Git::Files { hash, dir } => commit_files(output, &target(dir)?, &hash)?,
        Git::Tracking { dir } => tracking(output, dir)?,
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
