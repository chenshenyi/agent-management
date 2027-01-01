//! 視窗命令裡屬於 Git 分頁的值。

use am_core::locale::tr;
use clap::ValueEnum;
use serde::{Deserialize, Serialize};

/// Git 分頁的歷史列哪些 commit
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum HistoryScope {
    #[value(help = tr("The current branch"))]
    Current,
    #[value(help = tr("Every branch and worktree, with the graph"))]
    All,
}

/// 改動清單裡的三組
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum GitSection {
    Conflicts,
    Staged,
    Unstaged,
}
