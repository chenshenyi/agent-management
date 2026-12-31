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

/// Git 分頁裡可以直接調高度的區；歷史區是剩下的
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum SplitSection {
    #[default]
    Changes,
    Branches,
}

/// Git 分頁的區塊
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum GitSection {
    #[value(help = tr("The whole changes area"))]
    Changes,
    History,
    #[value(help = tr("The three groups in the list of changes"))]
    Conflicts,
    Staged,
    Unstaged,
    Branches,
    Stashes,
    #[value(help = tr("What the branch changed compared with its parent"))]
    Compare,
}
