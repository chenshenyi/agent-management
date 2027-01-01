//! 側欄卡片上的 MR（`plugin` 介面的內建實作）：背景用 `gh` 或 `glab` 查，一家一個，結果留一段時間（見 [`cache`]）。
//! 一次問只回傳查好的，沒查的丟到背景去查，舊的重查好之前先留著；有東西在等時間隔縮短，第一個結果幾秒內就出現。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use am_plugin::{Chip, Method, Plugin, Query, Response, Target};

use crate::cache::{self, FRESH, RETRY};
use crate::{Forge, MergeRequest, latest};

/// 一輪最多查幾個，免得一次開出一堆行程
const BATCH: usize = 40;
const BUSY: Duration = Duration::from_secs(1);
const IDLE: Duration = Duration::from_secs(60);

type Key = (String, String);

#[derive(Debug, Clone)]
struct Known {
    /// 什麼時候問的
    at: SystemTime,
    request: Option<MergeRequest>,
    /// 重查沒成功，`request` 是上一次的：早一點再試
    failed: bool,
    /// 它的 repo 上一次改網站上的東西的記號
    mark: Option<PathBuf>,
}

impl Known {
    fn stale(&self) -> bool {
        cache::stale_by(self.mark.as_deref(), self.at, if self.failed { RETRY } else { FRESH })
    }
}

#[derive(Debug)]
struct Shared {
    forge: Forge,
    found: Mutex<HashMap<Key, Known>>,
    fetching: AtomicBool,
    /// 上一次問的時候還有沒查的
    waiting: AtomicBool,
}

#[derive(Debug)]
pub struct Cards {
    shared: Arc<Shared>,
}

impl Cards {
    #[must_use]
    pub fn new(forge: Forge) -> Self {
        let shared =
            Shared { forge, found: Mutex::default(), fetching: AtomicBool::default(), waiting: AtomicBool::default() };
        Self { shared: Arc::new(shared) }
    }
}

impl Shared {
    /// 查好的，與還沒查過或放太久的（最多一輪的量）
    fn split(&self, targets: &[Target]) -> (Vec<Chip>, Vec<Key>) {
        let mut chips = Vec::new();
        let mut missing = Vec::new();
        let Ok(found) = self.found.lock() else {
            return (chips, missing);
        };
        for target in targets.iter().filter(|one| !one.branch.is_empty()) {
            let key = (target.path.clone(), target.branch.clone());
            let known = found.get(&key);
            if let Some(mr) = known.and_then(|one| one.request.as_ref()) {
                let text = format!("{} {}", mr.reference(), mr.state.label());
                chips.push(Chip { path: target.path.clone(), text, tone: mr.state.tone().to_owned() });
            }
            if known.is_none_or(Known::stale) {
                missing.push(key);
            }
        }
        missing.truncate(BATCH);
        (chips, missing)
    }

    /// 在背景查；已經有一輪在查就等下次
    fn fetch(self: &Arc<Self>, missing: Vec<Key>) {
        if missing.is_empty() || self.fetching.swap(true, Ordering::AcqRel) {
            return;
        }
        let this = Arc::clone(self);
        drop(thread::spawn(move || {
            // 先全部換上存著的：很快，剛開 App 時不用一個一個等網站
            let asked: Vec<Key> = missing.into_iter().filter(|key| !this.recall(key)).collect();
            for key in asked {
                this.ask(key);
            }
            this.fetching.store(false, Ordering::Release);
        }));
    }

    fn known(&self, key: &Key) -> Option<Known> {
        self.found.lock().ok()?.get(key).cloned()
    }

    fn put(&self, key: Key, known: Known) {
        if let Ok(mut found) = self.found.lock() {
            found.insert(key, known);
        }
    }

    /// 還沒查過的先用存著的；回傳是不是這樣就夠新了
    fn recall(&self, key: &Key) -> bool {
        if self.known(key).is_some() {
            return false;
        }
        let (path, branch) = key;
        let Some((request, at)) = cache::recall(|| latest(Path::new(path), branch, self.forge)) else {
            return false;
        };
        let known = Known { at, request, failed: false, mark: cache::mark(Path::new(path)) };
        let enough = !known.stale();
        self.put(key.clone(), known);
        enough
    }

    /// 問網站；沒問到就留著上一次的
    fn ask(&self, key: Key) {
        let (path, branch) = &key;
        let found = cache::record(|| latest(Path::new(path), branch, self.forge));
        let mark = cache::mark(Path::new(path));
        // 從來沒查到過的（沒登入）不急著再試
        let (request, failed) = found.answer.map_or_else(
            |_| {
                let before = self.known(&key).and_then(|one| one.request);
                let failed = before.is_some();
                (before, failed)
            },
            |request| (request, false),
        );
        self.put(key, Known { at: found.at, request, failed, mark });
    }
}

impl Plugin for Cards {
    fn interval(&self) -> Duration {
        let busy = self.shared.fetching.load(Ordering::Acquire) || self.shared.waiting.load(Ordering::Acquire);
        if busy { BUSY } else { IDLE }
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Card {
            return Ok(Response::default());
        }
        let (chips, missing) = self.shared.split(&query.targets);
        self.shared.waiting.store(!missing.is_empty(), Ordering::Release);
        self.shared.fetch(missing);
        Ok(Response { chips, ..Response::default() })
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use am_plugin::Target;

    use super::{Cards, FRESH, Known, MergeRequest, RETRY};
    use crate::{Forge, MrState};

    fn target(path: &str, branch: &str) -> Target {
        Target { path: path.to_owned(), branch: branch.to_owned() }
    }

    #[test]
    fn answers_what_is_known_and_asks_for_the_rest() {
        let cards = Cards::new(Forge::GitHub);
        let known = |request, age: Duration, failed| Known {
            at: SystemTime::now().checked_sub(age).unwrap(),
            request,
            failed,
            mark: None,
        };
        {
            let mut found = cards.shared.found.lock().unwrap();
            let request = |number, state| {
                Some(MergeRequest { forge: Forge::GitHub, number, state, url: String::new(), base: String::new() })
            };
            let key = |name: &str| (format!("/{name}"), "x".to_owned());
            for (name, state) in
                [("a", MrState::Open), ("b", MrState::Draft), ("c", MrState::Merged), ("d", MrState::Closed)]
            {
                found.insert(key(name), known(request(7, state), Duration::ZERO, false));
            }
            found.insert(key("none"), known(None, Duration::ZERO, false));
            found.insert(key("old"), known(request(8, MrState::Open), FRESH, false));
            found.insert(key("failed"), known(request(9, MrState::Open), RETRY, true));
        }
        let targets = [
            target("/a", "x"),
            target("/b", "x"),
            target("/c", "x"),
            target("/d", "x"),
            target("/none", "x"),
            target("/old", "x"),
            target("/failed", "x"),
            target("/new", "x"),
            target("/nobranch", ""),
        ];
        let (chips, missing) = cards.shared.split(&targets);
        let shown: Vec<(&str, &str, &str)> =
            chips.iter().map(|one| (one.path.as_str(), one.text.as_str(), one.tone.as_str())).collect();
        assert_eq!(
            shown,
            [
                ("/a", "#7 Open", "mr-open"),
                ("/b", "#7 Draft", "mr-draft"),
                ("/c", "#7 Merged", "mr-merged"),
                ("/d", "#7 Closed", "mr-closed"),
                ("/old", "#8 Open", "mr-open"),
                ("/failed", "#9 Open", "mr-open"),
            ]
        );
        // 舊的留著看，同時去重查
        assert_eq!(missing, ["/old", "/failed", "/new"].map(|path| (path.to_owned(), "x".to_owned())));
    }
}
