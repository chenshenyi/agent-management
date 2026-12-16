//! 操作開著的視窗。

use std::fs;
use std::path::{Path, PathBuf};

use clap::Subcommand;

use crate::actions::Context;
use crate::model::panel::{Command, Panel};
use crate::system::problem::{Outcome, Problem};

#[derive(Debug, Subcommand)]
pub enum Ui {
    /// 選取資料夾、repo、worktree（路徑）或 session（id）
    Select { target: String },
    /// 展開或收合一個資料夾、repo、worktree
    Toggle { path: PathBuf },
    /// 打開設定頁
    Settings {
        /// 停在這個 repo 的 worktree 位置
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// 重新掃描資料夾
    Rescan,
}

fn canonical(path: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(path).map_err(|error| Problem::io("開啟", path, &error))
}

pub fn ui(context: &Context, action: Ui) -> Outcome {
    let command = match action {
        Ui::Select { target } => {
            // 路徑就用路徑，其他當成 session id
            let target = match fs::canonicalize(&target) {
                Ok(path) => path.display().to_string(),
                Err(_) => context.store.find(&target)?.id,
            };
            Command::Select { target }
        }
        Ui::Toggle { path } => Command::Toggle { target: canonical(&path)? },
        Ui::Settings { repo } => Command::Settings { repository: repo.as_deref().map(canonical).transpose()? },
        Ui::Rescan => Command::Rescan,
    };
    Panel::new(&context.local.state()).send(&command)
}
