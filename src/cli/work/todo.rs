//! 資料夾的待辦命令。

use std::env;
use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::{Context, todo};
use crate::cli::output::Output;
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
    /// 移除一項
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
            let lines: Vec<String> = items
                .iter()
                .map(|one| format!("{}  [{}]  {}", one.id, if one.done { "x" } else { " " }, one.text))
                .collect();
            let value = items
                .iter()
                .map(|one| json!({ "id": one.id, "text": one.text, "done": one.done, "created_at": one.created_at }))
                .collect();
            output.emit(&Value::Array(value), &lines);
        }
        Todo::Add { text, dir } => {
            let added = todo::add(context, &directory(dir)?, &text)?;
            output.emit(&json!({ "id": added.id, "text": added.text }), &[format!("{}  {}", added.id, added.text)]);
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
