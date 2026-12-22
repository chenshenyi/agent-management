//! 檔案、搜尋與 git 的命令。

use am_git::changes;
use std::collections::BTreeSet;
use std::env;
use std::path::PathBuf;
use std::slice;
use std::sync::atomic::AtomicBool;

use clap::{Args, Subcommand};
use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::inspect::{self, Target, View};
use crate::actions::plugins::hosts;
use crate::cli::output::Output;
use am_core::problem::{Outcome, Problem};
use am_diff::{Kind, Line};
use am_explorer::git::changes::Status;
use am_explorer::replace::Scope;
use am_explorer::search::{self, Query};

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

#[expect(clippy::struct_excessive_bools, reason = "命令列的旗標，一個旗標一個欄位")]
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
    /// 把符合的換成這段字（沒帶 --apply 只預覽）
    #[arg(long)]
    replace: Option<String>,
    /// 真的改寫檔案
    #[arg(long, requires = "replace")]
    apply: bool,
    /// 取代時只換第一處
    #[arg(long, requires = "replace")]
    first: bool,
    /// 只取代這個檔案（相對搜尋的資料夾）
    #[arg(long, requires = "replace")]
    file: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum Git {
    /// 目前分支跟上游差幾個 commit（側欄卡片的 ↑↓；不連網）
    Tracking {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// remote 的網頁位址（`--open` 用瀏覽器開，等於視窗 Git 分頁的按鈕）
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
    /// commit 歷史
    Log {
        #[arg(short = 'n', long, default_value_t = 50)]
        limit: usize,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 一個 commit 的訊息與改動；`--file` 只看其中一個檔案
    Show {
        hash: String,
        /// 只看這個檔案（相對 repo 根目錄）
        #[arg(long)]
        file: Option<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 一個 commit 動到哪些檔案
    Files {
        hash: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 用 AI 依改動寫一則 commit message（只印出來，不 commit）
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
    let current = || env::current_dir().map_err(|error| Problem::Fatal(format!("讀不到目前的資料夾：{error}")));
    Target::open(&dir.map_or_else(current, Ok)?)
}

/// 目前分支最近的 MR（用已登入的 `gh` 或 `glab`，沒有就回報沒有）
pub fn merge_request(context: &Context, output: Output, dir: Option<PathBuf>) -> Outcome {
    let target = target(dir)?;
    let top = target.top.ok_or_else(|| Problem::Refused("這裡不是 git repo".to_owned()))?;
    let branch = changes::branch(&top);
    let found = am_forge::lookup(&top, &branch, hosts(&context.config));
    let value = found.as_ref().map_or_else(
        || json!({ "branch": branch, "mr": null }),
        |one| json!({ "branch": branch, "mr": { "number": one.number, "state": one.state.name(), "url": one.url } }),
    );
    let line = found.map_or_else(
        || format!("{branch}：沒有 MR（或 gh／glab 沒安裝、沒登入、被移除）"),
        |one| format!("{branch}：{} {} {}", one.reference(), one.state.label(), one.url),
    );
    output.emit(&value, &[line]);
    Ok(())
}

fn tracking(output: Output, dir: Option<PathBuf>) -> Outcome {
    let target = target(dir)?;
    let top = target.top.ok_or_else(|| Problem::Refused("這裡不是 git repo".to_owned()))?;
    let branch = changes::branch(&top);
    let found = am_git::tracking(&top)?.get(&branch).copied();
    let value = json!({ "branch": branch, "ahead": found.map(|one| one.ahead), "behind": found.map(|one| one.behind) });
    let line = found.map_or_else(
        || format!("{branch}：沒有上游"),
        |one| format!("{branch}：領先 {}、落後 {}", one.ahead, one.behind),
    );
    output.emit(&value, &[line]);
    Ok(())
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
        lines.push("…太多，只列前面的".to_owned());
    }
    output.emit(&json!({ "files": files, "truncated": summary.truncated }), &lines);
    Ok(())
}

fn replace(output: Output, target: &Target, query: &Query, scope: Scope<'_>, apply: bool) -> Outcome {
    let done = inspect::replace(target, query, scope, None, apply)?;
    let files: Vec<Value> = done.files.iter().map(|file| json!({ "path": file.path, "count": file.count })).collect();
    let mut lines: Vec<String> = done.files.iter().map(|file| format!("{}  {} 處", file.path, file.count)).collect();
    lines.extend(done.skipped.iter().map(|path| format!("略過（不是 UTF-8）：{path}")));
    let verb = if apply { "已取代" } else { "（預覽；加 --apply 執行）" };
    lines.push(format!("{verb} {} 處", done.total()));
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

pub fn git(context: &Context, output: Output, action: Git) -> Outcome {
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
        Git::Diff { path, staged, dir } => print_diff(output, &inspect::diff(&target(dir)?, &path, staged)?),
        Git::Stage { paths, dir } => inspect::stage(&target(dir)?, &paths)?,
        Git::Unstage { paths, dir } => inspect::unstage(&target(dir)?, &paths)?,
        Git::Commit { message, dir } => {
            let printed = inspect::commit(&target(dir)?, &message)?;
            output.emit(&json!({ "output": printed }), &[printed.trim_end().to_owned()]);
        }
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
                .map(|one| format!("{}  {}  （{}，{}）", one.short, one.subject, one.author, one.when))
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
