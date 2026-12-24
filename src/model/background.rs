//! 背景執行一個指令的條件：快速指令與 worktree 的準備步驟都用。

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use am_core::locale::tr;
use am_core::trf;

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
    /// 排進佇列，輪到才跑
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub queue: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    /// 結束碼；被訊號結束是 128 加訊號
    Exit(i32),
    TimedOut,
    Stopped,
}

impl End {
    pub const fn succeeded(self) -> bool {
        matches!(self, Self::Exit(0))
    }

    pub fn label(self) -> String {
        match self {
            Self::Exit(0) => tr("Succeeded").to_owned(),
            Self::Exit(code) => trf!("Failed (exit code {code})", code),
            Self::TimedOut => tr("Timed out").to_owned(),
            Self::Stopped => tr("Stopped").to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// 在佇列裡，還沒輪到
    Waiting,
    Running,
    Ended(End),
    /// 照顧它的行程不見了（例：重新開機）
    Interrupted,
}

impl State {
    /// 還沒結束
    pub const fn active(self) -> bool {
        matches!(self, Self::Waiting | Self::Running)
    }

    /// 給程式讀的名稱，不跟著語系變
    pub const fn name(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Ended(End::Exit(0)) => "succeeded",
            Self::Ended(End::Exit(_)) => "failed",
            Self::Ended(End::TimedOut) => "timed_out",
            Self::Ended(End::Stopped) => "stopped",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Waiting => tr("Waiting its turn").to_owned(),
            Self::Running => tr("Running").to_owned(),
            Self::Ended(end) => end.label(),
            Self::Interrupted => tr("Interrupted").to_owned(),
        }
    }
}
