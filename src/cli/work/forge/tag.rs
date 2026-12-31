//! 標籤的命令，跟右側欄的標籤分頁同一份資料。

use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::inspect::Target;
use crate::actions::remote::tag;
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
    /// Make a tag on the current commit
    Create {
        name: String,
        /// On this commit or branch instead
        #[arg(long)]
        from: Option<String>,
        /// Makes an annotated tag with this message
        #[arg(long, default_value = "")]
        message: String,
        /// Push it to the remote too
        #[arg(long)]
        push: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Push a tag to the remote; never overwrites one that is there
    Push {
        name: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Delete a tag here; its commit is printed, so it can be made again
    Delete {
        name: String,
        /// Delete the one on the remote instead; the one here stays
        #[arg(long)]
        remote: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn list(output: Output, target: &Target) -> Outcome {
    let found = tags::list(target.repository()?)?;
    let value: Vec<Value> = found
        .iter()
        .map(|one| json!({ "name": one.name, "commit": one.commit, "at": one.at, "subject": one.subject }))
        .collect();
    let lines: Vec<String> =
        found.iter().map(|one| format!("{}  {}  {}", one.name, ago(one.at), one.subject)).collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

pub fn run(output: Output, action: Tag) -> Outcome {
    let open = |dir: Option<PathBuf>| Target::open(&folder(dir)?);
    let told = match action {
        Tag::List { dir } => return list(output, &open(dir)?),
        Tag::Create { name, from, message, push, dir } => {
            tag::create(&open(dir)?, &name, from.as_deref(), &message, push)?
        }
        Tag::Push { name, dir } => tag::push(&open(dir)?, &name)?,
        Tag::Delete { name, remote: true, dir } => tag::delete_remote(&open(dir)?, &name)?,
        Tag::Delete { name, dir, .. } => tag::delete(&open(dir)?, &name)?,
    };
    output.emit(&json!({ "message": told }), &[told]);
    Ok(())
}
