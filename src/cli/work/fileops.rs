//! 檔案與資料夾的新增、改名、移動、刪除。

use std::env;
use std::path::PathBuf;

use clap::Subcommand;
use serde_json::json;

use crate::actions::fileops;
use crate::cli::output::Output;
use crate::system::problem::{Outcome, Problem};

/// 路徑都相對 `--dir`（省略時用目前的資料夾），不能跑到它外面；不會蓋掉已經存在的東西
#[derive(Debug, Subcommand)]
pub enum File {
    /// 新增空檔案
    New {
        path: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 新增資料夾
    Mkdir {
        path: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 改名或搬移
    Mv {
        from: String,
        to: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 移到垃圾桶（可以拿回來）
    Rm {
        path: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn root(dir: Option<PathBuf>) -> Outcome<PathBuf> {
    dir.map_or_else(|| env::current_dir().map_err(|error| Problem::Fatal(format!("讀不到目前的資料夾：{error}"))), Ok)
}

/// 把 `a/b/c` 拆成上一層 `a/b` 與名稱 `c`
fn split(path: &str) -> (&str, &str) {
    path.trim_end_matches('/').rsplit_once('/').unwrap_or(("", path))
}

pub fn run(output: Output, action: File) -> Outcome {
    let (created, message) = match action {
        File::New { path, dir } => {
            let (parent, name) = split(&path);
            (fileops::create_file(&root(dir)?, parent, name)?, "已新增")
        }
        File::Mkdir { path, dir } => {
            let (parent, name) = split(&path);
            (fileops::create_folder(&root(dir)?, parent, name)?, "已新增資料夾")
        }
        File::Mv { from, to, dir } => (fileops::move_entry(&root(dir)?, &from, &to)?, "已移到"),
        File::Rm { path, dir } => {
            fileops::trash(&root(dir)?, &path)?;
            (path, "已移到垃圾桶")
        }
    };
    output.emit(&json!({ "path": created }), &[format!("{message}：{created}")]);
    Ok(())
}
