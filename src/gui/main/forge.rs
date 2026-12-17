//! 側欄卡片上的 MR：背景用 `gh` 查，結果記在記憶體裡一段時間，查好了通知畫面重畫。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::system::forge::{self, MergeRequest};

/// 查過的結果留多久
const FRESH: Duration = Duration::from_secs(600);
/// 一輪最多查幾個，免得一次開出一堆 `gh`
const BATCH: usize = 40;

type Key = (PathBuf, String);

/// 查詢的結果：還沒查過（或過期了），或查過了（可能沒有 MR）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    Unfetched,
    Fetched(Option<MergeRequest>),
}

#[derive(Debug, Default)]
pub struct Forge {
    found: Mutex<HashMap<Key, (Instant, Option<MergeRequest>)>>,
    fetching: AtomicBool,
    changed: AtomicBool,
}

impl Forge {
    /// 查過且還新鮮的結果
    pub fn get(&self, directory: &Path, branch: &str) -> Lookup {
        let Ok(found) = self.found.lock() else {
            return Lookup::Unfetched;
        };
        match found.get(&(directory.to_path_buf(), branch.to_owned())) {
            Some((at, request)) if at.elapsed() < FRESH => Lookup::Fetched(request.clone()),
            Some(_) | None => Lookup::Unfetched,
        }
    }

    /// 把還沒查或過期的排進背景查；已經有一輪在查就等下次
    pub fn want(self: &Arc<Self>, targets: Vec<Key>) {
        let missing: Vec<Key> = targets
            .into_iter()
            .filter(|(directory, branch)| self.get(directory, branch) == Lookup::Unfetched)
            .take(BATCH)
            .collect();
        if missing.is_empty() || self.fetching.swap(true, Ordering::AcqRel) {
            return;
        }
        let this = Arc::clone(self);
        drop(thread::spawn(move || {
            for (directory, branch) in missing {
                let request = forge::lookup(&directory, &branch);
                if let Ok(mut found) = this.found.lock() {
                    found.insert((directory, branch), (Instant::now(), request));
                }
                this.changed.store(true, Ordering::Release);
            }
            this.fetching.store(false, Ordering::Release);
        }));
    }

    /// 有新結果時回傳真，並清掉標記
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }
}
