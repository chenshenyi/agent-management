//! pipeline 與它的工作：GitHub 是 Actions 的 workflow run 與 job，GitLab 是 pipeline 與 job。唯讀查詢，
//! 重跑、取消、啟動是核可卡片送的（本程式的 `approval/send`）。

mod github;
pub(crate) mod gitlab;
pub mod log;

use std::path::Path;

use jiff::Timestamp;
use serde::Serialize;

use crate::Forge;
use crate::api::Site;
use crate::board::{served, signed_in};
use am_core::locale::{tr, tr_in};

/// 最近的一次最多列幾筆
pub const RECENT: usize = 30;
/// 目前分支另外最多列幾筆：它的可能早就被擠出最近的那幾筆
pub const OF_BRANCH: usize = 10;
/// 一筆最多看幾個工作（網站一頁的上限）
pub const JOBS: usize = 100;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Passed,
    Failed,
    Cancelled,
    Skipped,
    /// 等人按（GitLab 的 manual 工作、GitHub 要核准的）
    Manual,
    Running,
    Waiting,
    #[default]
    Unknown,
}

impl Status {
    /// 兩家寫的字；不認得的是 [`Self::Unknown`]
    pub(crate) fn of(word: &str) -> Self {
        match word {
            "success" => Self::Passed,
            "failed" | "failure" | "timed_out" | "startup_failure" => Self::Failed,
            "canceled" | "cancelled" => Self::Cancelled,
            "skipped" | "neutral" | "stale" => Self::Skipped,
            "manual" | "action_required" => Self::Manual,
            "running" | "in_progress" | "canceling" => Self::Running,
            "queued"
            | "pending"
            | "waiting"
            | "requested"
            | "created"
            | "preparing"
            | "waiting_for_resource"
            | "waiting_for_callback"
            | "scheduled" => Self::Waiting,
            _ => Self::Unknown,
        }
    }

    /// 給人看的一句話；不認得的照網站寫的 `word`
    #[must_use]
    pub fn label(self, word: &str) -> String {
        match self {
            Self::Passed => tr_in("pipeline", "Passed"),
            Self::Failed => tr("Failed"),
            Self::Cancelled => tr("Cancelled"),
            Self::Skipped => tr("Skipped"),
            Self::Manual => tr("Waiting for someone"),
            Self::Running => tr("Running"),
            Self::Waiting => tr("Waiting"),
            Self::Unknown => word,
        }
        .to_owned()
    }

    /// 語意色
    #[must_use]
    pub const fn tone(self) -> &'static str {
        match self {
            Self::Passed => "success",
            Self::Failed => "danger",
            Self::Manual | Self::Waiting => "warning",
            Self::Running => "accent",
            Self::Cancelled | Self::Skipped | Self::Unknown => "muted",
        }
    }

    /// 還會自己往下走：要更常重查，也可以取消
    #[must_use]
    pub const fn active(self) -> bool {
        matches!(self, Self::Running | Self::Waiting)
    }
}

/// 一筆 pipeline（workflow run）
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Run {
    pub id: u64,
    /// 給人看的號碼（`#12`）
    pub reference: String,
    /// workflow 或 pipeline 的名稱；GitLab 沒取名的是空的
    pub name: String,
    /// 那個 commit 的標題
    pub title: String,
    pub branch: String,
    pub commit: String,
    pub url: String,
    pub status: Status,
    /// `status` 給人看的寫法
    pub state: String,
    /// 什麼時候建立的（Unix 秒）
    pub created: Option<i64>,
    /// 花了多久（秒）；還在跑的是到現在
    pub seconds: Option<u64>,
}

impl Run {
    /// `CI #12`
    #[must_use]
    pub fn label(&self) -> String {
        format!("{} {}", self.name, self.reference).trim_start().to_owned()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Job {
    pub id: u64,
    pub name: String,
    /// GitLab 的 stage；GitHub 是空的
    pub stage: String,
    pub url: String,
    pub status: Status,
    pub state: String,
    /// 失敗了也不算整個失敗
    pub allow_failure: bool,
    pub seconds: Option<u64>,
}

/// 一個工作與它在哪一筆
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Detail {
    pub job: Job,
    pub run: Run,
}

/// 一筆裡的工作
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Jobs {
    /// 照 stage（GitLab）或網站給的順序
    pub jobs: Vec<Job>,
    /// 超過 [`JOBS`] 個，只列了一部分
    pub partial: bool,
}

/// 目前分支的與其他最近的
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Overview {
    pub branch: String,
    pub current: Vec<Run>,
    /// 最近的，不含 `current` 列過的
    pub others: Vec<Run>,
}

impl Overview {
    pub fn all(&self) -> impl Iterator<Item = &Run> {
        self.current.iter().chain(&self.others)
    }

    #[must_use]
    pub fn active(&self) -> bool {
        self.all().any(|one| one.status.active())
    }
}

/// 花了多久：`45s`、`3m 20s`、`1h 5m`
#[must_use]
pub fn took(seconds: u64) -> String {
    let (minutes, rest) = (seconds.div_euclid(60), seconds.rem_euclid(60));
    match minutes {
        0 => format!("{rest}s"),
        1..=59 => format!("{minutes}m {rest}s"),
        _ => format!("{}h {}m", minutes.div_euclid(60), minutes.rem_euclid(60)),
    }
}

/// 兩邊時間（RFC 3339）差幾秒；沒給結束的算到現在
pub(crate) fn lasted(start: &str, end: Option<&str>) -> Option<u64> {
    let start: Timestamp = start.parse().ok()?;
    let end: Timestamp = match end {
        Some(end) => end.parse().ok()?,
        None => Timestamp::now(),
    };
    u64::try_from(end.as_second().saturating_sub(start.as_second())).ok()
}

fn seconds_of(time: &str) -> Option<i64> {
    time.parse::<Timestamp>().ok().map(Timestamp::as_second)
}

fn ready<T>(directory: &Path, forge: Forge, read: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    served(directory, forge)?;
    read().map_err(|problem| signed_in(&problem, forge))
}

/// `branch` 空的（detached）就只有最近的
///
/// # Errors
///
/// repo 不在那一家、`gh`／`glab` 沒安裝、沒登入、沒有 remote 或連不上。
pub fn overview(directory: &Path, forge: Forge, branch: &str) -> Result<Overview, String> {
    ready(directory, forge, || {
        let (current, mut others) = match forge {
            Forge::GitHub => github::runs(&Site::here(directory, forge), branch)?,
            Forge::GitLab => gitlab::runs(directory, branch)?,
        };
        others.retain(|one| current.iter().all(|own| own.id != one.id));
        Ok(Overview { branch: branch.to_owned(), current, others })
    })
}

/// # Errors
///
/// 同 [`overview`]，或沒有這一筆。
pub fn jobs(directory: &Path, forge: Forge, run: u64) -> Result<Jobs, String> {
    let site = Site::here(directory, forge);
    ready(directory, forge, || match forge {
        Forge::GitHub => github::jobs(&site, run),
        Forge::GitLab => gitlab::jobs(&site, run),
    })
}

/// 一筆本身
///
/// # Errors
///
/// 同 [`jobs`]。
pub fn run(directory: &Path, forge: Forge, id: u64) -> Result<Run, String> {
    let site = Site::here(directory, forge);
    ready(directory, forge, || match forge {
        Forge::GitHub => github::run(&site, id),
        Forge::GitLab => gitlab::run(&site, id),
    })
}

/// 一個工作與它那一筆
///
/// # Errors
///
/// 同 [`overview`]，或沒有這個工作。
pub fn job(directory: &Path, forge: Forge, id: u64) -> Result<Detail, String> {
    let site = Site::here(directory, forge);
    ready(directory, forge, || match forge {
        Forge::GitHub => github::job(&site, id),
        Forge::GitLab => gitlab::job(&site, id),
    })
}

#[cfg(test)]
mod tests {
    use super::{Status, lasted, took};

    #[test]
    fn both_sites_words_mean_the_same_thing() {
        for (word, status, active) in [
            ("success", Status::Passed, false),
            ("timed_out", Status::Failed, false),
            ("in_progress", Status::Running, true),
            ("queued", Status::Waiting, true),
            ("manual", Status::Manual, false),
            ("new-word", Status::Unknown, false),
        ] {
            assert_eq!((Status::of(word), Status::of(word).active()), (status, active), "{word}");
        }
        assert_eq!(Status::Unknown.label("new-word"), "new-word");
        assert_eq!(lasted("2026-01-01T00:00:00Z", Some("2026-01-01T00:01:05.5Z")), Some(65));
        assert_eq!(lasted("", None), None);
        assert_eq!([took(45), took(200), took(3900)], ["45s", "3m 20s", "1h 5m"]);
    }
}
