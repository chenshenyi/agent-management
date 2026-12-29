//! `memory`：agent 會讀到的說明檔與 Claude Code 存下的記憶；跟右側欄的「記憶」分頁同一組動作。

use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use super::folder;
use super::output::Output;
use super::work::fileops::standard_input;
use super::work::session::sent;
use crate::actions::claude::memory::{self, Note};
use crate::actions::{Context, edit};
use am_core::problem::Outcome;

#[derive(Debug, Subcommand)]
pub enum Memory {
    /// List the files, from the ones read everywhere to the ones of this folder
    List {
        /// Folder, repo or worktree; the current folder when omitted
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Print one of the files that `list` shows
    Show {
        file: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Replace the content of a file with standard input
    Write {
        file: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Move a file to the Trash
    Rm {
        file: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Create a CLAUDE.md
    New {
        /// Start a session in which an agent reads the folder and writes it (this uses quota once)
        #[arg(long)]
        generate: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn value(one: &Note) -> Value {
    json!({ "kind": one.kind.name(), "path": one.path, "label": one.label })
}

fn line(one: &Note) -> String {
    format!("{}  {}", one.kind.name(), one.path.display())
}

pub fn run(context: &Context, output: Output, action: Memory) -> Outcome {
    match action {
        Memory::List { dir } => {
            let found = memory::list(context, &folder(dir)?)?;
            output.emit(&found.iter().map(value).collect(), &found.iter().map(line).collect::<Vec<_>>());
        }
        Memory::Show { file, dir } => {
            let note = memory::find(context, &folder(dir)?, &file)?;
            let text = edit::read(&note.path)?;
            output.emit(&json!({ "path": note.path, "text": text }), &[text.trim_end().to_owned()]);
        }
        Memory::Write { file, dir } => {
            let note = memory::find(context, &folder(dir)?, &file)?;
            let text = standard_input()?;
            edit::write(&note.path, &edit::read(&note.path)?, &text)?;
        }
        Memory::Rm { file, dir } => memory::remove(&memory::find(context, &folder(dir)?, &file)?)?,
        Memory::New { generate: false, dir } => {
            let made = memory::create(&folder(dir)?)?;
            output.emit(&value(&made), &[line(&made)]);
        }
        Memory::New { generate: true, dir } => {
            let (made, launch) = memory::generate(context, &folder(dir)?)?;
            sent(output, &made.id, launch);
        }
    }
    Ok(())
}
