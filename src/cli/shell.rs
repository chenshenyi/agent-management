//! `shell`：視窗裡的終端機。只能開、換到與關，不能替使用者打字（見 `actions/web/terminals.rs`）。

use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use super::output::Output;
use crate::actions::Context;
use crate::actions::web::{pages, terminals};
use crate::model::panel::Terminal as Request;
use am_core::problem::Outcome;

#[derive(Debug, Subcommand)]
pub enum Shell {
    /// List the open terminals
    List,
    /// Open one in a folder
    New {
        /// The one selected in the window when omitted
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Show one in the window
    Show {
        /// The one you looked at last when omitted
        id: Option<String>,
    },
    /// Close one; the window asks first when a program is still running in it
    Close {
        /// The one shown now when omitted
        id: Option<String>,
    },
}

fn list(context: &Context, output: Output) -> Outcome {
    let found = terminals::list(context)?;
    let values = found.iter().map(|one| json!({ "id": one.id, "title": one.label(), "directory": one.directory }));
    let lines: Vec<String> =
        found.iter().map(|one| format!("{}  {}  {}", one.id, one.label(), one.directory.display())).collect();
    output.emit(&Value::Array(values.collect()), &lines);
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Shell) -> Outcome {
    // 找不到在這裡就說，不等視窗
    let known = |id: Option<String>| id.map(|one| terminals::get(context, &one).map(|found| found.id)).transpose();
    let request = match action {
        Shell::List => return list(context, output),
        // 沒指定的資料夾是空的，由視窗決定
        Shell::New { dir } => {
            Request::New { directory: dir.map_or_else(|| Ok(PathBuf::new()), |one| pages::place(&one))? }
        }
        Shell::Show { id } => Request::Show { id: known(id)? },
        Shell::Close { id } => Request::Close { id: known(id)? },
    };
    terminals::send(context, request)
}
