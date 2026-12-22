//! 快速指令的定義，存在 `quick.json`（XDG data）。

mod cron;
pub mod schedule;

use std::path::PathBuf;
use std::time::Duration;

use clap::ValueEnum;
use jiff::{Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};

use am_core::file;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use schedule::Schedule;

/// 檔案格式版本（docs/formats.md）
const VERSION: u32 = 2;

/// 刪掉的留多久
pub const KEEP_DELETED: Duration = Duration::from_hours(30 * 24);

/// 排定的時間過了多久還算準時；視窗沒開或電腦睡著而超過的是「錯過」
const GRACE: Duration = Duration::from_secs(300);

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

/// 話交給哪個 session
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Receiver {
    #[default]
    New,
    /// 已經開著的優先，沒有才新開
    #[value(help = tr("The topmost one in the folder; starts one if there is none"))]
    Top,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Job {
    /// 開一個終端機執行
    Terminal {
        command: String,
        /// 成功後關掉終端機
        close: bool,
    },
    Background {
        command: String,
        #[serde(flatten)]
        limits: Limits,
    },
    Prompt {
        prompt: String,
        session: Receiver,
    },
}

impl Job {
    /// 指令或要說的話
    pub fn text(&self) -> &str {
        match self {
            Self::Terminal { command, .. } | Self::Background { command, .. } => command,
            Self::Prompt { prompt, .. } => prompt,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Terminal { .. } => tr("Terminal"),
            Self::Background { .. } => tr("Background"),
            Self::Prompt { .. } => "Agent",
        }
    }
}

/// 使用者決定的部分
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Definition {
    pub name: String,
    /// 屬於哪個資料夾（正規化過）；裡面的資料夾都看得到，手動執行時在當時選的那個跑。排程在這裡執行
    pub directory: PathBuf,
    pub job: Job,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<Schedule>,
    /// 錯過的排程補跑一次；否則等下一次
    #[serde(default)]
    pub catch_up: bool,
    /// 排程到了先跑這個指令，結束碼不是 0 就跳過這一次；空的是一律執行。手動執行不檢查
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub only_if: String,
}

/// 排程檢查沒過，跳過的那一次
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    /// Unix 秒
    pub at: i64,
    /// 檢查指令的結束碼
    pub code: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quick {
    /// 短代號，命令列用它指定
    pub id: String,
    #[serde(flatten)]
    pub definition: Definition,
    /// 排程暫停中
    #[serde(default)]
    pub paused: bool,
    /// 下一次從這個時間（Unix 秒）往後算：排程設定、上一次觸發或恢復的時間
    #[serde(default)]
    pub anchor: i64,
    /// 上一次排程沒能開始的原因
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub problem: String,
    /// 上一次排程是檢查沒過而跳過的
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<Skipped>,
}

impl Quick {
    /// 下一次排程的時間；沒有排程或暫停中是 `None`
    pub fn next(&self, now: &ZonedDateTime) -> Option<ZonedDateTime> {
        let schedule = self.definition.schedule.as_ref().filter(|_| !self.paused)?;
        let anchor = Timestamp::from_second(self.anchor).ok()?;
        schedule.next(&anchor.to_zoned_datetime(now.time_zone().clone()))
    }

    /// 到時間了就往前推進，回傳這一次要不要真的跑（錯過而不補跑的不跑）
    pub fn take_due(&mut self, now: &ZonedDateTime) -> bool {
        let Some(planned) = self.next(now).filter(|planned| planned <= now) else {
            return false;
        };
        self.anchor = now.timestamp().as_second();
        let late = now.duration_since(&planned).unsigned_abs();
        late <= GRACE || self.definition.catch_up
    }
}

/// 刪掉的，過了 [`KEEP_DELETED`] 才真的不見
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deleted {
    #[serde(flatten)]
    pub quick: Quick,
    /// 刪掉的時間（Unix 秒）
    pub deleted: i64,
}

impl Deleted {
    /// 還剩幾天（不足一天算一天）；過期了是 `None`
    pub fn days_left(&self, now: Timestamp) -> Option<u64> {
        let gone = u64::try_from(now.as_second().saturating_sub(self.deleted)).unwrap_or_default();
        KEEP_DELETED.as_secs().checked_sub(gone).filter(|left| *left > 0).map(|left| left.div_ceil(24 * 60 * 60))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Quicks {
    pub version: u32,
    pub commands: Vec<Quick>,
    /// 近期刪除的，新的在前
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub deleted: Vec<Deleted>,
}

/// 用代號（或它的開頭）找第幾個；不唯一或找不到都是錯誤
fn position<'quick>(all: impl Iterator<Item = &'quick Quick>, prefix: &str) -> Outcome<usize> {
    let mut matching = all.enumerate().filter(|(_, one)| !prefix.is_empty() && one.id.starts_with(prefix));
    match (matching.next(), matching.next()) {
        (Some((at, _)), None) => Ok(at),
        (None, _) => Err(Problem::Refused(trf!("No quick command {prefix}", prefix))),
        (Some(_), Some(_)) => Err(Problem::Refused(trf!("{prefix} matches more than one; give more of it", prefix))),
    }
}

impl Quicks {
    pub fn find(&mut self, prefix: &str) -> Outcome<&mut Quick> {
        let at = position(self.commands.iter(), prefix)?;
        self.commands.get_mut(at).ok_or_else(|| Problem::Refused(trf!("No quick command {prefix}", prefix)))
    }

    /// 近期刪除裡的第幾個
    pub fn find_deleted(&self, prefix: &str) -> Outcome<usize> {
        position(self.deleted.iter().map(|one| &one.quick), prefix)
    }
}

#[derive(Debug, Clone)]
pub struct QuickFile {
    path: PathBuf,
    lock: PathBuf,
}

impl QuickFile {
    pub const fn new(path: PathBuf, lock: PathBuf) -> Self {
        Self { path, lock }
    }

    pub fn load(&self) -> Outcome<Quicks> {
        file::load(&self.path)
    }

    pub fn update(&self, change: impl FnOnce(&mut Quicks) -> Outcome) -> Outcome {
        file::update(&self.path, &self.lock, |quicks: &mut Quicks| {
            quicks.version = VERSION;
            change(quicks)
        })
    }
}

#[cfg(test)]
mod tests {
    use jiff::ZonedDateTime;

    use super::{Definition, Job, Limits, Quick, Receiver, Schedule};

    fn quick(schedule: &str, anchor: &str) -> Quick {
        Quick {
            id: "a".to_owned(),
            definition: Definition {
                name: "n".to_owned(),
                directory: "/a".into(),
                job: Job::Prompt { prompt: "p".to_owned(), session: Receiver::Top },
                schedule: Some(Schedule::parse(schedule).unwrap()),
                catch_up: false,
                only_if: String::new(),
            },
            paused: false,
            anchor: anchor.parse::<ZonedDateTime>().unwrap().timestamp().as_second(),
            problem: String::new(),
            skipped: None,
        }
    }

    #[test]
    fn a_due_command_runs_once_and_missed_ones_only_when_asked() {
        let at = |text: &str| format!("2026-12-22T{text}[Asia/Taipei]").parse::<ZonedDateTime>().unwrap();
        let fresh = || quick("09:00", "2026-12-22T08:00[Asia/Taipei]");

        let mut one = fresh();
        assert!(!one.take_due(&at("08:59")));
        assert!(one.take_due(&at("09:01")));
        assert!(!one.take_due(&at("09:02")), "同一次不能跑兩遍");

        // 視窗下午才開：錯過了，等明天；勾了補跑才跑，而且只跑一次
        let mut missed = fresh();
        assert!(!missed.take_due(&at("15:00")) && !missed.take_due(&at("15:01")));
        assert_eq!(missed.next(&at("15:01")).unwrap().to_string(), "2026-12-23T09:00:00+08:00[Asia/Taipei]");
        let mut caught = fresh();
        caught.definition.catch_up = true;
        assert!(caught.take_due(&at("15:00")) && !caught.take_due(&at("15:01")));

        let mut paused = fresh();
        paused.paused = true;
        assert!(!paused.take_due(&at("09:01")) && paused.next(&at("09:01")).is_none());
    }

    #[test]
    fn the_file_format_is_readable_and_stable() {
        let mut one = quick("mon 09:00", "2026-12-22T08:00[Asia/Taipei]");
        let limits = Limits { timeout_seconds: Some(60), ..Limits::default() };
        one.definition.job = Job::Background { command: "make".to_owned(), limits };
        let value = serde_json::to_value(&one).unwrap();
        assert_eq!((&value["schedule"], &value["job"]["type"]), (&"0 9 * * 1".into(), &"background".into()));
        assert_eq!(value["job"]["timeout_seconds"], 60);
        assert_eq!(serde_json::from_value::<Quick>(value).unwrap(), one);
    }
}
