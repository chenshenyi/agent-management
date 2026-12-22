//! 側欄卡片上的 MR（`plugin` 介面的內建實作）：背景用 `gh` 查，結果記在記憶體裡一段時間。
//! 一次問只回傳查好的，沒查的丟到背景去查；有東西在等時間隔縮短，第一個結果幾秒內就出現。

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use am_plugin::{Chip, Method, Plugin, Query, Response, Target};

use crate::{Hosts, MergeRequest, MrState, SharedHosts, lookup};

/// 查過的結果留多久
const FRESH: Duration = Duration::from_secs(600);
/// 一輪最多查幾個，免得一次開出一堆 `gh`
const BATCH: usize = 40;
const BUSY: Duration = Duration::from_secs(1);
const IDLE: Duration = Duration::from_secs(60);

type Key = (String, String);
/// 查到的時間、當時問的是哪幾家（使用者改了就要重查）與結果
type Known = (Instant, Hosts, Option<MergeRequest>);

#[derive(Debug, Default)]
struct Shared {
    found: Mutex<HashMap<Key, Known>>,
    hosts: SharedHosts,
    fetching: AtomicBool,
    /// 上一次問的時候還有沒查的
    waiting: AtomicBool,
}

#[derive(Debug, Default)]
pub struct Cards {
    shared: Arc<Shared>,
}

/// 這個狀態在卡片上的語意色
const fn tone(state: MrState) -> &'static str {
    match state {
        MrState::Open => "success",
        MrState::Draft => "muted",
        MrState::Merged => "accent",
        MrState::Closed => "danger",
    }
}

impl Cards {
    #[must_use]
    pub fn new(hosts: SharedHosts) -> Self {
        Self { shared: Arc::new(Shared { hosts, ..Shared::default() }) }
    }
}

impl Shared {
    /// 查好而且還新鮮的；其餘的回傳（最多一輪的量）
    fn split(&self, targets: &[Target]) -> (Vec<Chip>, Vec<Key>) {
        let mut chips = Vec::new();
        let mut missing = Vec::new();
        let hosts = self.hosts.get();
        let Ok(found) = self.found.lock() else {
            return (chips, missing);
        };
        for target in targets.iter().filter(|one| !one.branch.is_empty()) {
            let key = (target.path.clone(), target.branch.clone());
            match found.get(&key) {
                Some((at, asked, request)) if at.elapsed() < FRESH && *asked == hosts => {
                    if let Some(mr) = request {
                        let text = format!("{} {}", mr.reference(), mr.state.label());
                        chips.push(Chip { path: target.path.clone(), text, tone: tone(mr.state).to_owned() });
                    }
                }
                Some(_) | None => missing.push(key),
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
            for (path, branch) in missing {
                let hosts = this.hosts.get();
                let request = lookup(Path::new(&path), &branch, hosts);
                if let Ok(mut found) = this.found.lock() {
                    found.insert((path, branch), (Instant::now(), hosts, request));
                }
            }
            this.fetching.store(false, Ordering::Release);
        }));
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
    use std::time::Instant;

    use am_plugin::Target;

    use super::{Cards, MergeRequest, MrState};
    use crate::{Forge, Hosts};

    fn target(path: &str, branch: &str) -> Target {
        Target { path: path.to_owned(), branch: branch.to_owned() }
    }

    #[test]
    fn answers_what_is_known_and_asks_for_the_rest() {
        let cards = Cards::default();
        {
            let mut found = cards.shared.found.lock().unwrap();
            let request =
                |number, state| Some(MergeRequest { forge: Forge::GitHub, number, state, url: String::new() });
            for (name, state) in
                [("a", MrState::Open), ("b", MrState::Draft), ("c", MrState::Merged), ("d", MrState::Closed)]
            {
                found.insert((format!("/{name}"), "x".to_owned()), (Instant::now(), Hosts::ALL, request(7, state)));
            }
            found.insert(("/none".to_owned(), "x".to_owned()), (Instant::now(), Hosts::ALL, None));
        }
        let targets = [
            target("/a", "x"),
            target("/b", "x"),
            target("/c", "x"),
            target("/d", "x"),
            target("/none", "x"),
            target("/new", "x"),
            target("/nobranch", ""),
        ];
        let (chips, missing) = cards.shared.split(&targets);
        let shown: Vec<(&str, &str, &str)> =
            chips.iter().map(|one| (one.path.as_str(), one.text.as_str(), one.tone.as_str())).collect();
        assert_eq!(
            shown,
            [
                ("/a", "#7 開啟", "success"),
                ("/b", "#7 草稿", "muted"),
                ("/c", "#7 已合併", "accent"),
                ("/d", "#7 已關閉", "danger"),
            ]
        );
        assert_eq!(missing, [("/new".to_owned(), "x".to_owned())]);

        // 停用一家：用舊的那幾家查到的不算數，全部重查
        assert!(cards.shared.hosts.set(Hosts { github: false, gitlab: true }));
        let (after, again) = cards.shared.split(&targets);
        assert!(after.is_empty() && again.len() == 6, "{after:?} {again:?}");
    }
}
