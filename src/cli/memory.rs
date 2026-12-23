//! `memory`：agent 會讀到的說明檔與 Claude Code 存下的記憶；跟右側欄的「記憶」分頁同一組動作。

use std::io::{self, Read as _};
use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use super::output::Output;
use super::work::session::{directory_or_current, sent};
use crate::actions::Context;
use crate::actions::claude::memory::{self, Note};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 從 stdin 最多讀多少
const LIMIT: u64 = 512 * 1024;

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
            let found = memory::list(context, &directory_or_current(dir)?)?;
            output.emit(&found.iter().map(value).collect(), &found.iter().map(line).collect::<Vec<_>>());
        }
        Memory::Show { file, dir } => {
            let note = memory::find(context, &directory_or_current(dir)?, &file)?;
            let text = memory::read(&note)?;
            output.emit(&json!({ "path": note.path, "text": text }), &[text.trim_end().to_owned()]);
        }
        Memory::Write { file, dir } => {
            let note = memory::find(context, &directory_or_current(dir)?, &file)?;
            let mut text = String::new();
            let read = io::stdin().lock().take(LIMIT.saturating_add(1)).read_to_string(&mut text);
            read.map_err(|error| Problem::Fatal(trf!("Could not read standard input: {error}", error)))?;
            if u64::try_from(text.len()).is_ok_and(|length| length > LIMIT) {
                return Err(Problem::Refused(tr("That is too long for an instruction file").to_owned()));
            }
            memory::write(&note, &memory::read(&note)?, &text)?;
        }
        Memory::Rm { file, dir } => memory::remove(&memory::find(context, &directory_or_current(dir)?, &file)?)?,
        Memory::New { generate: false, dir } => {
            let made = memory::create(&directory_or_current(dir)?)?;
            output.emit(&value(&made), &[line(&made)]);
        }
        Memory::New { generate: true, dir } => {
            let (made, launch) = memory::generate(context, &directory_or_current(dir)?)?;
            sent(output, &made.id, launch);
        }
    }
    Ok(())
}
