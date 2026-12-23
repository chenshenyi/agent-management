//! 背景執行一個指令的條件：快速指令與 worktree 的準備步驟都用。

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

/// 背景執行完要不要跳系統通知
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Notify {
    #[default]
    Never,
    /// 以前還有「每次都通知」，當作失敗時通知
    #[serde(alias = "always")]
    Failure,
}

/// 背景執行的條件
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// 每一次最多跑幾秒；`None` 不限
    pub timeout_seconds: Option<u64>,
    /// 失敗或逾時後再試幾次
    pub retries: u8,
    /// 上一次還沒跑完也能再跑一個
    pub parallel: bool,
    pub notify: Notify,
    /// 排進 pueue，輪到才跑
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub queue: bool,
}
