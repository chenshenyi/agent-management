//! 一個 session：一個 git worktree 上的一段 Claude Code 對話。

pub mod claude;
pub mod hooked;
pub mod marks;
pub mod queue;
pub mod skills;
pub mod store;

use std::ops::Not;
use std::path::PathBuf;

use am_core::locale::tr;
use am_core::trf;
use serde::{Deserialize, Serialize};

/// 狀態檔的格式版本（docs/formats.md）
pub const FORMAT_VERSION: u32 = 11;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub version: u32,
    /// 同時是 Claude Code 的 session id
    pub id: String,
    pub title: String,
    /// claude 的工作目錄：資料夾、repo 或 worktree
    pub directory: PathBuf,
    /// RFC 3339
    pub created_at: String,
    /// 以下只給這個 session 用；沒有的照設定
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Claude Code 的 `--permission-mode`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_style: Option<String>,
    /// 開它的 session，做完要回報給它；使用者自己開的沒有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_to: Option<String>,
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
            Err(trf!("The working directory is gone: {directory}", directory = self.directory.display()))
        }
    }
}

/// 話交給哪個 session
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Receiver {
    #[default]
    New,
    /// 已經開著的優先，沒有才新開
    Top,
    /// 指定的那一個；它不在了就是失敗，不換成別的
    Id(String),
}

impl Receiver {
    /// 命令列的寫法：`new`、`top`，其他是 session 的代號
    pub fn parse(text: &str) -> Self {
        match text {
            "new" => Self::New,
            "top" => Self::Top,
            id => Self::Id(id.to_owned()),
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

/// 最近一段（背景執行，或在終端機裡）怎麼結束的
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exit {
    pub code: Option<i32>,
    /// 背景執行時因為需要確認而被拒絕的動作（例：`WebFetch：https://…`）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denied: Vec<String>,
    /// 背景執行時被使用者的 hook 擋下的動作；不影響狀態
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooked: Vec<hooked::Blocked>,
    /// 終端機關掉時 agent 還沒做完
    #[serde(default, skip_serializing_if = "Not::not")]
    pub cut: bool,
    /// 只規劃時寫好了計畫，等使用者看
    #[serde(default, skip_serializing_if = "Not::not")]
    pub planned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    /// 額度用完，背景行程在等重置後接著做
    WaitingLimit,
    /// 背景執行停著，等使用者回答能不能做某件事
    Asking,
    /// 計畫寫好了，等使用者看過再動手
    Planned,
    InTerminal,
    Done,
    /// 有動作因為背景執行沒人能按確認而被拒絕，要在終端機接手才能繼續
    NeedsApproval,
    Failed,
    Interrupted,
    /// 只在終端機用過，或還沒給過背景任務
    Idle,
}

impl State {
    pub const ALL: [Self; 10] = [
        Self::Running,
        Self::WaitingLimit,
        Self::Asking,
        Self::Planned,
        Self::InTerminal,
        Self::Done,
        Self::NeedsApproval,
        Self::Failed,
        Self::Interrupted,
        Self::Idle,
    ];

    /// 狀態由鎖與結束紀錄推導；結果內容看對話紀錄（`transcripts`），不看 agent 自己寫的回報
    pub const fn derive(holder: Option<Mode>, exit: Option<&Exit>) -> Self {
        match holder {
            Some(Mode::Headless) => return Self::Running,
            Some(Mode::Terminal) => return Self::InTerminal,
            None => {}
        }
        match exit {
            Some(one) if !one.denied.is_empty() => Self::NeedsApproval,
            Some(one) if one.cut => Self::Interrupted,
            Some(Exit { code: Some(0), planned: true, .. }) => Self::Planned,
            Some(Exit { code: Some(0), .. }) => Self::Done,
            Some(_) => Self::Failed,
            None => Self::Interrupted,
        }
    }

    /// 背景行程還在（執行中、等額度、等使用者同意）
    pub const fn working(self) -> bool {
        matches!(self, Self::Running | Self::WaitingLimit | Self::Asking)
    }

    /// `--json` 裡的名稱
    pub const fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::WaitingLimit => "waiting_limit",
            Self::Asking => "asking",
            Self::Planned => "plan_ready",
            Self::InTerminal => "in_terminal",
            Self::Done => "done",
            Self::NeedsApproval => "needs_approval",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
            Self::Idle => "idle",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Running => tr("Running"),
            Self::WaitingLimit => tr("Waiting for quota"),
            Self::Asking => tr("Needs your answer"),
            Self::Planned => tr("Plan to review"),
            Self::InTerminal => tr("In terminal"),
            Self::Done => tr("Done"),
            Self::NeedsApproval => tr("Needs permission"),
            Self::Failed => tr("Failed"),
            Self::Interrupted => tr("Interrupted"),
            Self::Idle => tr("Idle"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::hooked::Blocked;
    use super::{Exit, Mode, State};

    #[test]
    fn state_follows_the_process() {
        let cases = [
            (Some(Mode::Headless), None, State::Running),
            (Some(Mode::Terminal), Some(1), State::InTerminal),
            (None, Some(0), State::Done),
            (None, Some(1), State::Failed),
            (None, None, State::Interrupted),
        ];
        let denied =
            Exit { code: Some(0), denied: vec!["WebFetch: https://example.com".to_owned()], ..Exit::default() };
        let cut = Exit { cut: true, ..Exit::default() };
        let planned = Exit { code: Some(0), planned: true, ..Exit::default() };
        assert_eq!(State::derive(None, Some(&planned)), State::Planned);
        assert_eq!(State::derive(Some(Mode::Headless), Some(&planned)), State::Running);
        assert_eq!(State::derive(None, Some(&Exit { code: Some(1), ..planned })), State::Failed);
        assert_eq!(State::derive(None, Some(&cut)), State::Interrupted);
        assert_eq!(State::derive(None, Some(&denied)), State::NeedsApproval);
        let hooked = Exit { code: Some(0), hooked: vec![Blocked::default()], ..Exit::default() };
        assert_eq!(State::derive(None, Some(&hooked)), State::Done);
        // 舊版寫的沒有這個欄位
        let old: Exit = serde_json::from_str(r#"{"code":0,"denied":["x"]}"#).unwrap();
        assert_eq!(old.hooked, []);
        for (holder, code, expected) in cases {
            let exit = code.map(|code| Exit { code: Some(code), ..Exit::default() });
            assert_eq!(State::derive(holder, exit.as_ref()), expected, "{holder:?} {code:?}");
        }
    }
}
