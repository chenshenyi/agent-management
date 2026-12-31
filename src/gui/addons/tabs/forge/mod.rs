//! 跟 GitHub、GitLab 有關的分頁，一個 extension 一個：MR、issue、pipeline、里程碑，與 git 的標籤。
//! 這裡是共用的部分：問哪一家、連網查的東西在背景查好記著，分頁先畫手上有的。

pub mod issue;
pub mod milestone;
pub mod mr;
pub mod pipeline;
pub mod tag;

use std::collections::HashMap;
use std::iter;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::actions::plugins::host;
use crate::actions::remote::hosting;
use crate::gui::addons::tabs::directory;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_forge::Forge;
use am_forge::board::Entry;
use am_forge::listing::{self, Kind};
use am_plugin::{Action, Query, Response, TabRow};

/// 查到的結果多久後重查
const FRESH: Duration = Duration::from_secs(60);

/// 哪個 repo、哪一家、查的是它的什麼（分支、一個項目的代號；整個 repo 的是空的）
type Key = (PathBuf, Forge, String);
/// 還在查，與上次查到的
type Known<T> = (bool, Option<Result<T, String>>);

#[derive(Debug)]
struct Slot<T> {
    loading: bool,
    /// 什麼時候查到的
    at: Option<Instant>,
    found: Option<Result<T, String>>,
}

impl<T> Slot<T> {
    /// 要不要（再）查：沒查過、放太久，或使用者要重查
    fn wants(&self, age: Duration, force: bool) -> bool {
        !self.loading && (force || self.at.is_none_or(|at| at.elapsed() >= age))
    }
}

/// 連網查的東西：同一個只有一份在查，查到了記著
#[derive(Debug)]
struct Lookup<T>(Arc<Mutex<HashMap<Key, Slot<T>>>>);

impl<T> Clone for Lookup<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Default for Lookup<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T: Clone + Send + 'static> Lookup<T> {
    fn lock(&self) -> MutexGuard<'_, HashMap<Key, Slot<T>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 該查的丟到背景查；`force` 是不管新不新鮮
    fn refresh(&self, key: &Key, force: bool, look: impl FnOnce() -> Result<T, String> + Send + 'static) {
        self.refresh_within(key, FRESH, force, look);
    }

    /// 同 [`Self::refresh`]，多舊算舊由呼叫的決定
    fn refresh_within(
        &self,
        key: &Key,
        age: Duration,
        force: bool,
        look: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) {
        let mut slots = self.lock();
        let slot = slots.entry(key.clone()).or_insert(Slot { loading: false, at: None, found: None });
        if !slot.wants(age, force) {
            return;
        }
        slot.loading = true;
        drop(slots);
        let (this, key) = (self.clone(), key.clone());
        drop(thread::spawn(move || {
            let done = Slot { loading: false, at: Some(Instant::now()), found: Some(look()) };
            this.lock().insert(key, done);
        }));
    }

    fn known(&self, key: &Key) -> Known<T> {
        self.lock().get(key).map_or((false, None), |slot| (slot.loading, slot.found.clone()))
    }

    /// 查到了而且沒有失敗的
    fn found(&self, key: &Key) -> Option<T> {
        self.known(key).1?.ok()
    }

    /// 下一次問就重查
    fn forget(&self, key: &Key) {
        self.lock().remove(key);
    }
}

/// 分頁正在看的 repo 最上層與要問的那一家；這次是使用者換一家時先記下來
fn place(context: &Context, query: &Query) -> Result<(PathBuf, Forge), String> {
    let look = || -> Outcome<(PathBuf, Forge)> {
        let target = Target::open(&directory(query).map_err(Problem::Refused)?)?;
        let top = target.repository()?;
        let picked = [Forge::GitHub, Forge::GitLab].into_iter().find(|one| query.action.as_deref() == Some(host(*one)));
        if let Some(forge) = picked {
            hosting::choose(context, top, forge)?;
        }
        Ok((top.to_path_buf(), hosting::forge(context, top)?))
    };
    look().map_err(|problem| problem.to_string())
}

/// 主機名稱看不出是哪一家時，讓使用者選的開關
fn sites(context: &Context, top: &Path, forge: Forge) -> Vec<Action> {
    let found = hosting::candidates(context, top).unwrap_or_default();
    let several = found.len() > 1;
    let all = found.into_iter().filter(|_| several);
    all.map(|one| Action { checked: one == forge, ..Action::new(host(one), one.name()) }).collect()
}

/// 網站上的一份清單，畫成一個標題與底下的列；點一列用瀏覽器打開。`refer` 是拖進對話時的種類，空的不能拖
fn listing(
    context: &Context,
    lookup: &Lookup<Vec<Entry>>,
    (kind, title, refer): (Kind, &str, &str),
    query: &Query,
) -> Result<Response, String> {
    let (top, forge) = place(context, query)?;
    let key = (top.clone(), forge, String::new());
    let place = top.clone();
    lookup.refresh(&key, query.action.as_deref() == Some("refresh"), move || listing::fetch(&place, forge, kind));
    let (pending, found) = lookup.known(&key);
    let (rows, mut lines) = match found {
        Some(Ok(all)) => (listed(title, refer, &all), Vec::new()),
        Some(Err(problem)) => (Vec::new(), vec![problem]),
        None => (Vec::new(), Vec::new()),
    };
    lines.extend(pending.then(|| tr("Loading…").to_owned()));
    let opened = match (query.action.as_deref(), query.item.as_deref()) {
        (None | Some("web"), Some(url)) if url.starts_with("https://") || url.starts_with("http://") => {
            inspect::open_url(url)
        }
        _ => Ok(()),
    };
    Ok(Response {
        rows,
        lines,
        pending,
        toggles: sites(context, &top, forge),
        corner: vec![Action::new("refresh", tr("Refresh")).icon("refresh")],
        message: opened.map_or_else(|problem| problem.to_string(), |()| String::new()),
        ..Response::default()
    })
}

fn listed(title: &str, refer: &str, all: &[Entry]) -> Vec<TabRow> {
    let rows = all.iter().map(|one| match refer {
        "" => entry(one, 1),
        kind => referred(kind, one, entry(one, 1)),
    });
    iter::once(heading(title, all.len())).chain(rows).collect()
}

fn heading(text: &str, count: usize) -> TabRow {
    TabRow { text: text.to_owned(), detail: count.to_string(), strong: true, ..TabRow::default() }
}

/// 能拖進對話的那一列：`kind` 是 `mr` 或 `issue`
fn referred(kind: &str, one: &Entry, row: TabRow) -> TabRow {
    TabRow { refer: format!("{kind}:{}", one.url), ..row }
}

/// 列的代號是網址：點了就打開它
fn entry(one: &Entry, depth: u32) -> TabRow {
    TabRow {
        id: one.url.clone(),
        text: format!("{} {}", one.reference, one.title).trim_start().to_owned(),
        detail: one.note.clone(),
        detail_tone: one.tone.to_owned(),
        depth,
        ..TabRow::default()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{Entry, FRESH, Lookup, Slot, listed};
    use am_forge::Forge;

    #[test]
    fn asks_again_when_old_or_told_to() {
        let slot = |age: Duration| Slot { loading: false, at: Instant::now().checked_sub(age), found: Some(Ok(1)) };
        assert!(Slot::<u8> { loading: false, at: None, found: None }.wants(FRESH, false));
        assert!(!slot(Duration::ZERO).wants(FRESH, false));
        assert!(slot(Duration::ZERO).wants(FRESH, true));
        assert!(slot(FRESH).wants(FRESH, false));
        assert!(!Slot { loading: true, ..slot(FRESH) }.wants(FRESH, true), "one question at a time");
    }

    #[test]
    fn each_branch_and_site_has_its_own_answer() {
        let lookup = Lookup::<u8>::default();
        let key = |branch: &str| (PathBuf::from("/r"), Forge::GitHub, branch.to_owned());
        let (send, receive) = mpsc::channel();
        lookup.refresh(&key("a"), false, move || receive.recv().map_err(|error| error.to_string()));
        assert_eq!(lookup.known(&key("a")), (true, None));
        send.send(7).unwrap();
        while lookup.known(&key("a")).0 {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(lookup.found(&key("a")), Some(7));
        assert_eq!(lookup.known(&key("b")), (false, None));
        lookup.forget(&key("a"));
        assert_eq!(lookup.found(&key("a")), None);
    }

    #[test]
    fn what_can_be_dragged_says_what_it_is() {
        let all = [Entry { title: "t".to_owned(), url: "https://x/1".to_owned(), ..Entry::default() }];
        let rows = listed("Open issues", "issue", &all);
        assert_eq!((rows[0].detail.as_str(), rows[1].text.as_str()), ("1", "t"));
        assert_eq!(rows[1].refer, "issue:https://x/1");
        assert_eq!(listed("x", "", &all)[1].refer, "");
    }
}
