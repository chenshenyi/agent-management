//! 一個 session：一個 git worktree 上的一段 Claude Code 對話。

pub mod claude;
pub mod hook;
pub mod report;
pub mod store;
pub mod transcripts;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use report::{Delivery, Verdict};

/// 目前只支援的 AI（側欄的圖示、之後換別家時用）
pub const PROVIDER: &str = "claude";

/// 狀態檔的格式版本（docs/formats.md）
pub const FORMAT_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub version: u32,
    /// 同時是 Claude Code 的 session id
    pub id: String,
    pub title: String,
    /// claude 的工作目錄：資料夾、repo 或 worktree
    pub directory: PathBuf,
    /// RFC 3339
    pub created_at: String,
    /// 只給這個 session 用的模型與 effort；沒有的照設定
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

impl Session {
    pub fn short_id(&self) -> String {
        self.id.chars().take(8).collect()
    }

    /// 工作目錄可能已經被刪掉（例：用 git 移除了 worktree）
    pub fn require_directory(&self) -> Result<(), String> {
        if self.directory.is_dir() {
            Ok(())
        } else {
            Err(format!("工作目錄已經不在了：{}", self.directory.display()))
        }
    }
}

/// 誰正在使用這個 session
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Headless,
    Terminal,
}

/// 無頭執行結束的紀錄
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exit {
    pub code: Option<i32>,
    /// 背景執行時因為需要確認而被拒絕的動作（例：`WebFetch：https://…`）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denied: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    InTerminal,
    Done,
    NeedsInput,
    /// 有動作因為背景執行沒人能按確認而被拒絕，要在終端機接手才能繼續
    NeedsApproval,
    Blocked,
    Failed,
    NoReport,
    Interrupted,
    /// 只在終端機用過，或還沒給過背景任務
    Idle,
}

impl State {
    pub fn derive(holder: Option<Mode>, delivery: Option<&Delivery>, exit: Option<&Exit>) -> Self {
        match holder {
            Some(Mode::Headless) => return Self::Running,
            Some(Mode::Terminal) => return Self::InTerminal,
            None => {}
        }
        if exit.is_some_and(|one| !one.denied.is_empty()) {
            return Self::NeedsApproval;
        }
        if let Some(delivery) = delivery {
            return delivery.report.as_ref().map_or(Self::NoReport, |report| match report.status {
                Verdict::Done => Self::Done,
                Verdict::NeedsInput => Self::NeedsInput,
                Verdict::Blocked => Self::Blocked,
                Verdict::Failed => Self::Failed,
            });
        }
        match exit {
            Some(Exit { code: Some(0), .. }) => Self::NoReport,
            Some(_) => Self::Failed,
            None => Self::Interrupted,
        }
    }

    /// `--json` 裡的名稱
    pub const fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::InTerminal => "in_terminal",
            Self::Done => "done",
            Self::NeedsInput => "needs_input",
            Self::NeedsApproval => "needs_approval",
            Self::Blocked => "blocked",
            Self::Failed => "failed",
            Self::NoReport => "no_report",
            Self::Interrupted => "interrupted",
            Self::Idle => "idle",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => "執行中",
            Self::InTerminal => "終端機中",
            Self::Done => "完成",
            Self::NeedsInput => "等你回覆",
            Self::NeedsApproval => "需要確認",
            Self::Blocked => "卡住",
            Self::Failed => "失敗",
            Self::NoReport => "沒有回報",
            Self::Interrupted => "中斷",
            Self::Idle => "閒置",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Exit, Mode, State};

    #[test]
    fn state_without_report_follows_process() {
        let cases = [
            (Some(Mode::Headless), None, State::Running),
            (Some(Mode::Terminal), Some(1), State::InTerminal),
            (None, Some(0), State::NoReport),
            (None, Some(1), State::Failed),
            (None, None, State::Interrupted),
        ];
        let denied = Exit { code: Some(0), denied: vec!["WebFetch：https://example.com".to_owned()] };
        assert_eq!(State::derive(None, None, Some(&denied)), State::NeedsApproval);
        for (holder, code, expected) in cases {
            let exit = code.map(|code| Exit { code: Some(code), denied: Vec::new() });
            assert_eq!(State::derive(holder, None, exit.as_ref()), expected, "{holder:?} {code:?}");
        }
    }
}
