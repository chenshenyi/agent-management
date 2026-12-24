//! 吃資源指令的佇列：誰排的、現在的樣子。存在哪裡、怎麼輪由 `actions::heavy` 決定。

use std::path::PathBuf;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::background::State;

/// 誰排的
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Session(String),
    Quick(String),
    Person,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub code: String,
    pub command: String,
    pub directory: PathBuf,
    pub origin: Origin,
    pub state: State,
    /// 輪到它的時間；還沒輪到是 `None`
    pub start: Option<Timestamp>,
    pub finish: Option<Timestamp>,
    pub log: PathBuf,
}

/// 整條隊伍的設定
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    /// 不再開始新的
    pub paused: bool,
    /// 同時跑幾個
    pub parallel: usize,
}

impl Default for Rules {
    fn default() -> Self {
        Self { paused: false, parallel: 1 }
    }
}

/// 佇列現在的樣子
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    pub rules: Rules,
    /// 照加入的順序
    pub entries: Vec<Entry>,
}

impl Board {
    pub fn find(&self, code: &str) -> Option<&Entry> {
        self.entries.iter().find(|one| one.code == code)
    }

    pub fn count(&self, state: State) -> usize {
        self.entries.iter().filter(|one| one.state == state).count()
    }
}
