//! 檔案、搜尋與 git 的命令。

use std::collections::BTreeSet;
use std::env;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use clap::{Args, Subcommand};
use serde_json::{Value, json};

use crate::actions::inspect::{self, Target, View};
use crate::cli::output::Output;
use crate::model::inspect::changes::Status;
use crate::model::inspect::diff::Kind;
use crate::model::inspect::search::{self, Query};
use crate::system::problem::{Outcome, Problem};

#[derive(Debug, Args)]
pub struct Files {
    /// 資料夾；省略時用目前的
    dir: Option<PathBuf>,
    /// 只看有改動的
    #[arg(long)]
    changed: bool,
    /// 路徑含這段字的
    #[arg(long, default_value = "")]
    filter: String,
    /// 展開這個子資料夾（可以給多次）
    #[arg(long)]
    expand: Vec<String>,
}

#[derive(Debug, Args)]
pub struct Search {
    pattern: String,
    /// 資料夾；省略時用目前的
    #[arg(long)]
    dir: Option<PathBuf>,
    #[arg(long)]
    regex: bool,
    #[arg(long)]
    case_sensitive: bool,
    /// 只找符合的路徑（可以給多次）
    #[arg(long)]
    include: Vec<String>,
    /// 排除符合的路徑（可以給多次）
    #[arg(long)]
    exclude: Vec<String>,
}

#[derive(Debug, Subcommand)]
pub enum Git {
    Status {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 一個檔案的 diff；路徑相對 repo 根目錄
    Diff {
        path: String,
        #[arg(long)]
        staged: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 暫存；沒給路徑是全部
    Stage {
        paths: Vec<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 取消暫存；沒給路徑是全部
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
}

fn target(dir: Option<PathBuf>) -> Outcome<Target> {
    let current = || env::current_dir().map_err(|error| Problem::Fatal(format!("讀不到目前的資料夾：{error}")));
    Target::open(&dir.map_or_else(current, Ok)?)
}

pub fn files(output: Output, args: Files) -> Outcome {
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
        lines.push("…太多，只列前面的".to_owned());
    }
    output.emit(&json!({ "entries": value, "truncated": truncated }), &lines);
    Ok(())
}

pub fn search(output: Output, args: Search) -> Outcome {
    let query = Query {
        pattern: args.pattern,
        regex: args.regex,
        case_sensitive: args.case_sensitive,
        include: args.include,
        exclude: args.exclude,
    };
    let directory = target(args.dir)?.directory;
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
        lines.push("…太多，只列前面的".to_owned());
    }
    output.emit(&json!({ "files": files, "truncated": summary.truncated }), &lines);
    Ok(())
}

pub fn git(output: Output, action: Git) -> Outcome {
    match action {
        Git::Status { dir } => {
            let overview = inspect::status(&target(dir)?)?;
            let changes: Vec<Value> = overview
                .changes
                .iter()
                .map(|change| {
                    json!({ "path": change.path, "original": change.original,
                            "staged": change.staged.map(Status::name), "unstaged": change.unstaged.map(Status::name) })
                })
                .collect();
            let mut lines = vec![format!("分支：{}", overview.branch)];
            lines.extend(overview.changes.iter().map(|change| {
                let letter = |status: Option<Status>| status.map_or(" ", Status::letter);
                format!("{}{} {}", letter(change.staged), letter(change.unstaged), change.path)
            }));
            output.emit(&json!({ "branch": overview.branch, "changes": changes }), &lines);
        }
        Git::Diff { path, staged, dir } => {
            let found = inspect::diff(&target(dir)?, &path, staged)?;
            let marker = |kind: Kind| match kind {
                Kind::Added => "+",
                Kind::Removed => "-",
                Kind::Context => " ",
                Kind::Note => "",
            };
            let lines: Vec<String> = found.iter().map(|line| format!("{}{}", marker(line.kind), line.text)).collect();
            let value: Vec<Value> = found
                .iter()
                .map(|line| json!({ "old": line.old, "new": line.new, "kind": marker(line.kind), "text": line.text }))
                .collect();
            output.emit(&Value::Array(value), &lines);
        }
        Git::Stage { paths, dir } => inspect::stage(&target(dir)?, &paths)?,
        Git::Unstage { paths, dir } => inspect::unstage(&target(dir)?, &paths)?,
        Git::Commit { message, dir } => {
            let printed = inspect::commit(&target(dir)?, &message)?;
            output.emit(&json!({ "output": printed }), &[printed.trim_end().to_owned()]);
        }
    }
    Ok(())
}
