//! 不休眠：開一個 `caffeinate` 跟著本程式的 PID，本程式結束（含當掉）時系統自動收掉。不改 `pmset`。

use std::process::{self, Child, Command, Stdio};
use std::time::Duration;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Method, Plugin, Query, Response};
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
            .map_err(|error| Problem::Fatal(trf!("Could not run caffeinate: {error}", error)))?;
        self.held = Some((mode, child));
        Ok(())
    }
}

/// 狀態列的一格；動作的 id 是按下去要換成的模式
impl Plugin for Awake {
    fn interval(&self) -> Duration {
        Duration::from_secs(60)
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method == Method::Action {
            let wanted = query.action.as_deref().and_then(|name| AwakeMode::from_str(name, false).ok());
            self.set(wanted.unwrap_or(AwakeMode::Off)).map_err(|problem| problem.to_string())?;
            return Ok(Response::default());
        }
        let current = self.mode();
        let choice = |mode: AwakeMode, id: &str, title: &str| Action {
            // 按選中的那一項是關掉
            id: if current == mode { "off" } else { id }.to_owned(),
            title: title.to_owned(),
            checked: current == mode,
            ..Action::default()
        };
        let text = match current {
            AwakeMode::Off => tr("Keep awake: off"),
            AwakeMode::Display => tr("Keep awake: display on"),
            AwakeMode::System => tr("Keep awake: display may sleep"),
        };
        Ok(Response {
            text: text.to_owned(),
            active: current != AwakeMode::Off,
            lines: vec![
                tr("Only works while the window is open. Press the selected one again to follow the system settings.")
                    .to_owned(),
            ],
            actions: vec![
                choice(AwakeMode::Display, "display", tr("Keep the display on")),
                choice(AwakeMode::System, "system", tr("Let the display sleep")),
            ],
            ..Response::default()
        })
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        drop(self.set(AwakeMode::Off));
    }
}
