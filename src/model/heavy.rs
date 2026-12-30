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
    /// 驗收卡片上的指令，值是卡片的代號
    Card(String),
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
    /// 排進來的時間
    pub added: Option<Timestamp>,
    /// 輪到之後最多跑幾秒；快速指令的逾時由它自己那一邊管，這裡是 `None`
    pub limit: Option<u64>,
}

fn between(from: Timestamp, to: Timestamp) -> i64 {
    to.as_second().saturating_sub(from.as_second()).max(0)
}

/// `75` 寫成 `1:15`
pub fn clock(seconds: i64) -> String {
    let part = |size: i64, wrap: i64| seconds.div_euclid(size).rem_euclid(wrap);
    if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds.div_euclid(3600), part(60, 60), part(1, 60))
    } else {
        format!("{}:{:02}", part(60, 60), part(1, 60))
    }
}

impl Entry {
    /// 排隊等了幾秒；還在等的是到 `now`
    pub fn waited(&self, now: Timestamp) -> Option<i64> {
        let until = self.start.or_else(|| (self.state == State::Waiting).then_some(now))?;
        Some(between(self.added?, until))
    }

    /// 跑了幾秒；還在跑的是到 `now`。沒輪到過、中斷而不知道何時停的是 `None`
    pub fn ran(&self, now: Timestamp) -> Option<i64> {
        let until = match self.state {
            State::Running => now,
            State::Waiting | State::Ended(_) | State::Interrupted => self.finish?,
        };
        Some(between(self.start?, until))
    }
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
