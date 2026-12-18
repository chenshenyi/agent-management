//! 資料夾的待辦命令。

use std::env;
use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::{Context, todo};
use crate::cli::output::Output;
use crate::model::todo::{Kind, outline};
use crate::system::problem::{Outcome, Problem};

/// 待辦是跟著資料夾（repo、worktree 各自一份）；`--dir` 省略時用目前的資料夾
#[derive(Debug, Subcommand)]
pub enum Todo {
    /// 列出待辦
    List {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 新增一項
    Add {
        text: String,
        /// 加在哪一項底下（代號）
        #[arg(long)]
        parent: Option<String>,
        /// todo、decision（等使用者決定）、review（等 code review）、running（AI 進行中）
        #[arg(long, default_value = "todo")]
        kind: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 標成完成（`--undo` 改回還沒完成）；代號可以只給開頭
    Done {
        id: String,
        #[arg(long)]
        undo: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 改類型：todo、decision、review、running
    Kind {
        id: String,
        kind: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 移除一項；子項目往上接
    Rm {
        id: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 移除全部已完成的
    Clear {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn directory(dir: Option<PathBuf>) -> Outcome<PathBuf> {
    dir.map_or_else(|| env::current_dir().map_err(|error| Problem::Fatal(format!("讀不到目前的資料夾：{error}"))), Ok)
}

pub fn run(context: &Context, output: Output, action: Todo) -> Outcome {
    match action {
        Todo::List { dir } => {
            let items = todo::list(context, &directory(dir)?)?;
            let ordered = outline(&items);
            let lines: Vec<String> = ordered
                .iter()
                .map(|(depth, one)| {
                    let mark = if one.done { "x" } else { " " };
                    let kind =
                        if one.kind == Kind::Todo { String::new() } else { format!("（{}）", one.kind.label()) };
                    format!("{}  {}[{mark}]  {}{kind}", one.id, "  ".repeat(*depth), one.text)
                })
                .collect();
            let value = ordered
                .iter()
                .map(|(depth, one)| {
                    json!({
                        "id": one.id, "text": one.text, "done": one.done, "created_at": one.created_at,
                        "kind": one.kind.name(), "parent": one.parent, "depth": depth,
                    })
                })
                .collect();
            output.emit(&Value::Array(value), &lines);
        }
        Todo::Add { text, parent, kind, dir } => {
            let kind = Kind::parse(&kind).map_err(Problem::Refused)?;
            let added = todo::add(context, &directory(dir)?, &text, kind, parent.as_deref())?;
            output.emit(&json!({ "id": added.id, "text": added.text }), &[format!("{}  {}", added.id, added.text)]);
        }
        Todo::Kind { id, kind, dir } => {
            todo::set_kind(context, &directory(dir)?, &id, Kind::parse(&kind).map_err(Problem::Refused)?)?;
        }
        Todo::Done { id, undo, dir } => todo::set_done(context, &directory(dir)?, &id, !undo)?,
        Todo::Rm { id, dir } => todo::remove(context, &directory(dir)?, &id)?,
        Todo::Clear { dir } => {
            let removed = todo::clear_done(context, &directory(dir)?)?;
            output.emit(&json!({ "removed": removed }), &[format!("移除 {removed} 項")]);
        }
    }
    Ok(())
}
