//! 標籤的命令，跟右側欄的標籤分頁同一份資料。

use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::inspect::Target;
use crate::cli::folder;
use crate::cli::output::Output;
use am_core::problem::Outcome;
use am_core::time::ago;
use am_git::tags;

#[derive(Debug, Subcommand)]
pub enum Tag {
    /// Tags of the repo, newest first
    List {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

pub fn run(output: Output, action: Tag) -> Outcome {
    match action {
        Tag::List { dir } => {
            let found = tags::list(Target::open(&folder(dir)?)?.repository()?)?;
            let value: Vec<Value> = found
                .iter()
                .map(|one| json!({ "name": one.name, "commit": one.commit, "at": one.at, "subject": one.subject }))
                .collect();
            let lines: Vec<String> =
                found.iter().map(|one| format!("{}  {}  {}", one.name, ago(one.at), one.subject)).collect();
            output.emit(&Value::Array(value), &lines);
            Ok(())
        }
    }
}
