//! 側欄卡片上跟上游的差距：背景問 git（一個 repo 一次），結果記在記憶體裡一段時間。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::system::git::{self, Branches};

/// 查過的結果至少留多久；commit 之後最慢這麼久才看得到
const FRESH: Duration = Duration::from_secs(30);
/// repo 多的時候每個再多留這麼久：查一個要幾毫秒的 CPU，固定間隔會讓背景一直忙（1000 個是 150 秒重查一輪）
const PER_REPOSITORY: Duration = Duration::from_millis(150);
/// 一輪最多查幾個 repo
const BATCH: usize = 100;

#[derive(Debug, Default)]
pub struct Tracking {
    found: Mutex<HashMap<PathBuf, (Instant, Branches)>>,
    fetching: AtomicBool,
    changed: AtomicBool,
}

impl Tracking {
    /// 卡片上的文字；還沒查到、沒有上游或一樣新是空的。過期的結果先照舊顯示，免得重查時閃爍
    pub fn label(&self, repository: &Path, branch: &str) -> String {
        let Ok(found) = self.found.lock() else {
            return String::new();
        };
        let track = found.get(repository).and_then(|(_, branches)| branches.get(branch));
        track.map_or_default(|one| one.label())
    }

    fn stale(&self, repository: &Path) -> bool {
        self.found.lock().is_ok_and(|found| {
            let count = u32::try_from(found.len()).unwrap_or(u32::MAX);
            let fresh = FRESH.max(PER_REPOSITORY.saturating_mul(count));
            found.get(repository).is_none_or(|(at, _)| at.elapsed() >= fresh)
        })
    }

    /// 把還沒查或過期的 repo 排進背景查；已經有一輪在查就等下次
    pub fn want(self: &Arc<Self>, repositories: impl IntoIterator<Item = PathBuf>) {
        let missing: Vec<PathBuf> = repositories.into_iter().filter(|one| self.stale(one)).take(BATCH).collect();
        if missing.is_empty() || self.fetching.swap(true, Ordering::AcqRel) {
            return;
        }
        let this = Arc::clone(self);
        drop(thread::spawn(move || {
            for repository in missing {
                // 讀不到（例：repo 剛被刪掉）當作沒有
                let branches = git::tracking(&repository).unwrap_or_default();
                if let Ok(mut found) = this.found.lock() {
                    let before = found.insert(repository, (Instant::now(), branches.clone()));
                    if before.map_or_default(|(_, old)| old) != branches {
                        this.changed.store(true, Ordering::Release);
                    }
                }
            }
            this.fetching.store(false, Ordering::Release);
        }));
    }

    /// 有不一樣的結果時回傳真，並清掉標記
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }
}
