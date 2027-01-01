//! 檔案與搜尋的命令。

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use clap::{Args, Subcommand};
use serde_json::{Value, json};

use super::cleanup::Cleanup;
use super::table::{self, Table};
use crate::actions::inspect::{self, Target, View};
use crate::actions::{Context, cleanup};
use crate::cli::folder;
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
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

pub(super) fn target(dir: Option<PathBuf>) -> Outcome<Target> {
    Target::open(&folder(dir)?)
}

#[derive(Debug, Subcommand)]
pub enum Look {
    /// File tree and git status
    Files(Files),
    /// Search the contents of files in a folder
    Search(Search),
    /// Find what development tools left behind and how much space it takes: things git ignores in your repos, and caches in the user folder. Lists them; give paths and --apply to move those to the Trash
    Cleanup(Cleanup),
    #[command(flatten)]
    Table(Table),
}

impl Look {
    pub const fn owner(&self) -> &'static str {
        match self {
            Self::Files(_) => "files",
            Self::Search(_) => "search",
            Self::Cleanup(_) => cleanup::PLUGIN,
            Self::Table(action) => action.owner(),
        }
    }
}

pub fn look(context: &Context, output: Output, action: Look) -> Outcome {
    match action {
        Look::Files(args) => files(output, args),
        Look::Search(args) => search(output, args),
        Look::Cleanup(args) => args.run(context, output),
        Look::Table(action) => table::run(output, action),
    }
}

fn files(output: Output, args: Files) -> Outcome {
    let view = View {
        expanded: args.expand.into_iter().collect::<BTreeSet<_>>(),
        changed_only: args.changed,
        filter: args.filter,
        compact: false,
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
