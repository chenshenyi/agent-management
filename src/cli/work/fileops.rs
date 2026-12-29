//! 檔案與資料夾的新增、改名、移動、刪除。

use std::io::{self, Read as _};
use std::path::PathBuf;

use clap::Subcommand;
use serde_json::json;

use crate::actions::{edit, fileops};
use crate::cli::folder;
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::relative::split;

/// 路徑都相對 `--dir`（省略時用目前的資料夾），不能跑到它外面；不會蓋掉已經存在的東西
#[derive(Debug, Subcommand)]
pub enum File {
    /// Create an empty file
    New {
        path: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Create a folder
    Mkdir {
        path: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Replace the content of a text file with standard input
    Write {
        path: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Rename or move
    Mv {
        from: String,
        to: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Move to the Trash (can be put back)
    Rm {
        path: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

/// 從 stdin 讀整份內容；比改得了的大就拒絕
pub fn standard_input() -> Outcome<String> {
    let mut text = String::new();
    let read = io::stdin().lock().take(edit::LIMIT.saturating_add(1)).read_to_string(&mut text);
    read.map_err(|error| Problem::Fatal(trf!("Could not read standard input: {error}", error)))?;
    if u64::try_from(text.len()).is_ok_and(|length| length > edit::LIMIT) {
        return Err(Problem::Refused(tr("This file is too large to edit here; open it in an editor").to_owned()));
    }
    Ok(text)
}

pub fn run(output: Output, action: File) -> Outcome {
    let (created, message) = match action {
        File::New { path, dir } => {
            let (parent, name) = split(&path);
            (fileops::create_file(&folder(dir)?, parent, name)?, tr("Created"))
        }
        File::Mkdir { path, dir } => {
            let (parent, name) = split(&path);
            (fileops::create_folder(&folder(dir)?, parent, name)?, tr("Created folder"))
        }
        File::Write { path, dir } => {
            let file = fileops::existing(&folder(dir)?, &path)?;
            edit::write(&file, &edit::read(&file)?, &standard_input()?)?;
            (path, tr("Saved"))
        }
        File::Mv { from, to, dir } => (fileops::move_entry(&folder(dir)?, &from, &to)?, tr("Moved to")),
        File::Rm { path, dir } => {
            fileops::trash(&folder(dir)?, &path)?;
            (path, tr("Moved to the Trash"))
        }
    };
    output.emit(&json!({ "path": created }), &[trf!("{message}: {created}", message, created)]);
    Ok(())
}
