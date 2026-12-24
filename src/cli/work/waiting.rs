//! 待處理總覽的命令，跟視窗的「Waiting for you」那一頁同一組動作。

use clap::Args;
use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::remote::requested;
use crate::actions::session::attention::{self, Entry, Open};
use crate::cli::output::Output;
use crate::model::session::marks;
use crate::system::clock::clock;
use am_core::problem::Outcome;

#[derive(Debug, Args)]
pub struct Waiting {
    /// Mark the result of this session as seen
    #[arg(long, value_name = "ID")]
    seen: Option<String>,
    /// Mark all results as seen; questions and approvals stay until you handle them
    #[arg(long, conflicts_with = "seen")]
    all_seen: bool,
    /// Ask GitHub now which MRs you are asked to review; otherwise the last answer the window got is listed
    #[arg(long, conflicts_with_all = ["seen", "all_seen"])]
    refresh: bool,
}

fn value(one: &Entry) -> Value {
    json!({
        "kind": one.kind.name(),
        "id": one.id,
        "title": one.title,
        "directory": one.directory,
        "at": one.at,
        "seen": one.seen,
        "muted": one.quiet,
    })
}

fn line(one: &Entry) -> String {
    let id = if one.open == Open::Session { one.id.chars().take(8).collect() } else { one.id.clone() };
    let time = one.at.map_or_default(|at| format!("  {}", clock(at)));
    format!("{id}  {}{time}  {}  {}", one.kind.label(), one.title, one.directory.display())
}

pub fn run(context: &Context, output: Output, action: Waiting) -> Outcome {
    if let Some(id) = action.seen {
        return marks::mark_seen(&context.store, &context.store.find(&id)?.id);
    }
    if action.all_seen {
        return attention::mark_all_seen(context).map(drop);
    }
    if action.refresh {
        requested::check(context)?;
    }
    let found = attention::list(context)?;
    let lines: Vec<String> = found.entries.iter().map(line).collect();
    output.emit(&Value::Array(found.entries.iter().map(value).collect()), &lines);
    // 一種來源讀不了時其他的照樣列出來
    found.problem.map_or(Ok(()), Err)
}

pub fn mute(context: &Context, id: &str, on: bool) -> Outcome {
    marks::set_quiet(&context.store, &context.store.find(id)?.id, on)
}
