//! 開發工具留下的東西：認出哪些可以重新產生（[`project`]、[`home`]），量各佔多少（[`measure`]）。
//!
//! 只看不刪，也不讀環境變數：家目錄與變數都由呼叫的人給，測試才不會碰到真的位置。

pub mod home;
pub mod measure;
pub mod project;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub use measure::Measured;

/// 幾天內動過的不先勾
pub const RECENT: Duration = Duration::from_hours(7 * 24);

/// 憑什麼說它可以刪
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// 跑這個指令就會再產生
    Built(&'static str),
    /// 這個工具需要時會再下載
    Fetched(&'static str),
    /// 裡面有 `CACHEDIR.TAG`：產生它的工具自己標成快取
    Tagged,
    /// 這個工具的快取，但裡面可能有拿不回來的東西
    Doubtful(&'static str),
    /// 在放快取的地方，但不認得是誰的
    Cache,
    /// 只知道 git 忽略它：可能是產物，也可能是只有這裡有的檔案
    Unknown,
}

impl Origin {
    /// 認得是什麼，而且可以重新產生
    #[must_use]
    pub const fn safe(self) -> bool {
        matches!(self, Self::Built(_) | Self::Fetched(_) | Self::Tagged)
    }
}

/// 找到的一個，還沒量
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub path: PathBuf,
    pub origin: Origin,
    /// 裡面本來就會有別人的 git repo（下載的套件），不當成使用者的；它自己就是 repo 時照樣算
    pub clones: bool,
}

/// 量好的一個
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub path: PathBuf,
    pub origin: Origin,
    pub bytes: u64,
    /// 裡面最新的檔案的時間
    pub used: Option<SystemTime>,
    /// 它的專案最後一次有動靜；`None` 是不屬於專案，或看不出來
    pub active: Option<SystemTime>,
    /// 裡面有 git repo 或 worktree：不是產物，不能清
    pub repository: bool,
    /// 有幾個 worktree 用符號連結共用它
    pub shared: usize,
}

impl Item {
    #[must_use]
    pub fn new(candidate: &Candidate, measured: &Measured) -> Self {
        Self {
            path: candidate.path.clone(),
            origin: candidate.origin,
            bytes: measured.bytes,
            used: measured.newest,
            active: None,
            repository: measured.checkout || (measured.repository && !candidate.clones),
            shared: 0,
        }
    }

    /// 最近動過；時間在未來（時鐘調過）或讀不到的也算
    #[must_use]
    pub fn recent(&self, now: SystemTime) -> bool {
        self.used.is_none_or(|used| within(used, now))
    }

    /// 它的專案最近有人在做：東西再舊也還用得到
    #[must_use]
    pub fn in_use(&self, now: SystemTime) -> bool {
        self.active.is_some_and(|active| within(active, now))
    }

    /// 先幫使用者勾好的：認得、很久沒用、清了不影響別的地方
    #[must_use]
    pub fn suggested(&self, now: SystemTime) -> bool {
        self.origin.safe() && !self.repository && self.shared == 0 && !self.recent(now) && !self.in_use(now)
    }
}

fn within(at: SystemTime, now: SystemTime) -> bool {
    now.duration_since(at).is_ok_and(|age| age < RECENT) || at > now
}

/// 不跟著走的檢查：是真的資料夾或檔案，不是符號連結
#[must_use]
pub fn real(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|found| !found.file_type().is_symlink())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::{Candidate, Item, Measured, Origin, RECENT};

    #[test]
    fn only_known_old_and_unshared_things_are_suggested() {
        let now = SystemTime::now();
        let old = now.checked_sub(RECENT + Duration::from_hours(1));
        let make = |origin, clones, measured: Measured| {
            Item::new(&Candidate { path: "/x".into(), origin, clones }, &measured).suggested(now)
        };
        let aged = Measured { newest: old, ..Measured::default() };
        assert!(make(Origin::Built("cargo build"), false, aged));
        for origin in [Origin::Unknown, Origin::Cache, Origin::Doubtful("Maven")] {
            assert!(!make(origin, false, aged), "{origin:?}");
        }
        assert!(!make(Origin::Tagged, false, Measured { newest: Some(now), ..aged }));
        assert!(!make(Origin::Tagged, false, Measured { newest: None, ..aged }));
        assert!(!make(Origin::Tagged, false, Measured { repository: true, ..aged }));
        assert!(make(Origin::Tagged, true, Measured { repository: true, ..aged }));
        assert!(!make(Origin::Tagged, true, Measured { repository: true, checkout: true, ..aged }));
        let shared = Item {
            shared: 1,
            ..Item::new(&Candidate { path: "/x".into(), origin: Origin::Tagged, clones: false }, &aged)
        };
        assert!(!shared.suggested(now));
        let busy = Item { shared: 0, active: Some(now), ..shared };
        assert!(!busy.suggested(now) && !busy.recent(now));
        assert!(Item { active: old, ..busy }.suggested(now));
    }
}
