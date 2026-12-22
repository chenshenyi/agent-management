//! `jump` 與 `chats`：視窗快速跳轉（Cmd+K、Cmd+P、Shift+Cmd+F）找到的東西。

use std::env;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use clap::{Args, Subcommand};
use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::jump;
use crate::actions::session::{past, search};
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

#[derive(Debug, Subcommand)]
pub enum Find {
    /// Find a folder, repo, worktree or session by name, or a file in a folder (the quick jump box)
    Jump(Jump),
    /// Search what you and the agent said in all Claude Code conversations on this computer (read-only)
    Chats(Chats),
}

#[derive(Debug, Args)]
pub struct Jump {
    /// Words that all have to appear in the name or in the folders above it; everything when omitted
    words: Vec<String>,
    /// Look for files in a folder instead (Cmd+P); changed files come first
    #[arg(long)]
    files: bool,
    /// Folder for `--files`; the current one when omitted
    #[arg(long, requires = "files")]
    dir: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct Chats {
    /// Text to look for, in one piece and ignoring case
    text: String,
    /// How many to list at most
    #[arg(short = 'n', long, default_value_t = jump::LIMIT)]
    limit: usize,
}

pub fn run(context: &Context, output: Output, action: Find) -> Outcome {
    match action {
        Find::Jump(args) => jump(context, output, args),
        Find::Chats(args) => {
            chats(context, output, &args);
            Ok(())
        }
    }
}

fn jump(context: &Context, output: Output, args: Jump) -> Outcome {
    let query = args.words.join(" ");
    if args.files {
        let current = || {
            env::current_dir()
                .map_err(|error| Problem::Fatal(trf!("Could not read the current folder: {error}", error)))
        };
        let found = jump::matching_files(&jump::list_files(&args.dir.map_or_else(current, Ok)?)?, &query);
        output.emit(&json!(found), &found);
        return Ok(());
    }
    let found = jump::matching(&jump::scan(context)?, &query);
    let value: Vec<Value> = found
        .iter()
        .map(|one| {
            let target = one.key.split_once(':').map_or(one.key.as_str(), |(_, target)| target);
            json!({ "kind": one.kind, "target": target, "title": one.title, "in": one.detail })
        })
        .collect();
    let lines: Vec<String> = found
        .iter()
        .map(|one| format!("{:<10}  {}  {}", one.kind, one.title, one.detail).trim_end().to_owned())
        .collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

fn chats(context: &Context, output: Output, args: &Chats) {
    let mut found = Vec::new();
    let more = search::chats(context, &args.text, args.limit, &AtomicBool::new(false), |hits| found.extend(hits));
    let value: Vec<Value> = found
        .iter()
        .map(|one| {
            json!({ "id": one.id, "directory": one.directory, "title": one.title, "turn": one.turn.saturating_add(1),
                    "who": if one.mine { "user" } else { "agent" }, "modified": past::modified_label(one.modified),
                    "before": one.before, "found": one.found, "after": one.after })
        })
        .collect();
    let mut lines: Vec<String> = found
        .iter()
        .map(|one| {
            let when = past::modified_label(one.modified);
            let turn = one.turn.saturating_add(1);
            format!("{when}  {} #{turn}  {}{}{}", one.id, one.before, one.found, one.after)
        })
        .collect();
    if more {
        lines.push(tr("…too many, only the first ones are listed").to_owned());
    }
    output.emit(&json!({ "chats": value, "truncated": more }), &lines);
}
