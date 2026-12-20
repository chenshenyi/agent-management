//! 不休眠：開一個 `caffeinate` 跟著本程式的 PID，本程式結束（含當掉）時系統自動收掉。不改 `pmset`。

use std::process::{self, Child, Command, Stdio};

use am_core::problem::{Outcome, Problem};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};

/// 不休眠：螢幕保持亮、螢幕可關閉，或照系統設定
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum AwakeMode {
    Off,
    Display,
    System,
}

#[derive(Debug, Default)]
pub struct Awake {
    held: Option<(AwakeMode, Child)>,
}

impl Awake {
    #[must_use]
    pub fn mode(&self) -> AwakeMode {
        self.held.as_ref().map_or(AwakeMode::Off, |(mode, _)| *mode)
    }

    /// 換成指定的模式；`Off` 是恢復照系統設定休眠
    ///
    /// # Errors
    ///
    /// 起不了 `caffeinate`。
    pub fn set(&mut self, mode: AwakeMode) -> Outcome {
        if let Some((_, mut child)) = self.held.take() {
            drop(child.kill());
            drop(child.wait());
        }
        // `-d` 螢幕不休眠（系統也跟著醒著）；`-i` 只擋系統閒置休眠
        let flag = match mode {
            AwakeMode::Off => return Ok(()),
            AwakeMode::Display => "-d",
            AwakeMode::System => "-i",
        };
        let child = Command::new("/usr/bin/caffeinate")
            .args([flag, "-w", &process::id().to_string()])
            .stdin(Stdio::null())
            .spawn()
            .map_err(|error| Problem::Fatal(format!("執行 caffeinate 失敗：{error}")))?;
        self.held = Some((mode, child));
        Ok(())
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        drop(self.set(AwakeMode::Off));
    }
}
