//! 跟 GitHub、GitLab 有關的分頁，一個 extension 一個：MR、issue、pipeline、里程碑，與 git 的標籤。
//! 這裡是共用的部分：問哪一家、連網查的東西在背景查好記著，分頁先畫手上有的。

mod cards;
pub mod issue;
pub mod milestone;
pub mod mr;
mod picking;
pub mod pipeline;
pub mod release;
mod send;
pub mod tag;

use std::collections::HashMap;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::actions::plugins::host;
use crate::actions::remote::hosting;
use crate::gui::addons::tabs::directory;
use am_core::problem::{Outcome, Problem};
use am_forge::Forge;
use am_forge::board::Entry;
use am_plugin::{Action, Query, TabRow};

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
    /// 第幾次問的：問的途中作廢的，回來時不算數
    round: u32,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self { loading: false, at: None, found: None, round: 0 }
    }
}

impl<T> Slot<T> {
    /// 要不要（再）查：沒查過、放太久，或使用者要重查
    fn wants(&self, age: Duration, force: bool) -> bool {
        !self.loading && (force || self.at.is_none_or(|at| at.elapsed() >= age))
    }
}

/// 連網查的東西：同一個只有一份在查，查到了記著
#[derive(Debug)]
struct Lookup<T, K = Key>(Arc<Mutex<HashMap<K, Slot<T>>>>);

impl<T, K> Clone for Lookup<T, K> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T, K> Default for Lookup<T, K> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T: Clone + Send + 'static, K: Clone + Eq + Hash + Send + 'static> Lookup<T, K> {
    fn lock(&self) -> MutexGuard<'_, HashMap<K, Slot<T>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 該查的丟到背景查；`force` 是不管新不新鮮
    fn refresh(&self, key: &K, force: bool, look: impl FnOnce() -> Result<T, String> + Send + 'static) {
        self.refresh_within(key, FRESH, force, look);
    }

    /// 同 [`Self::refresh`]，多舊算舊由呼叫的決定
    fn refresh_within(
        &self,
        key: &K,
        age: Duration,
        force: bool,
        look: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) {
        let mut slots = self.lock();
        let slot = slots.entry(key.clone()).or_default();
        if !slot.wants(age, force) {
            return;
        }
        slot.loading = true;
        slot.round += 1;
        let round = slot.round;
        drop(slots);
        let (this, key) = (self.clone(), key.clone());
        drop(thread::spawn(move || {
            let found = Some(look());
            if let Some(asked) = this.lock().get_mut(&key).filter(|asked| asked.round == round) {
                *asked = Slot { loading: false, at: Some(Instant::now()), found, round };
            }
        }));
    }

    fn known(&self, key: &K) -> Known<T> {
        self.lock().get(key).map_or((false, None), |slot| (slot.loading, slot.found.clone()))
    }

    /// 每一份查到了而且沒有失敗的
    fn every(&self) -> Vec<(K, T)> {
        let slots = self.lock();
        slots.iter().filter_map(|(key, slot)| Some((key.clone(), slot.found.clone()?.ok()?))).collect()
    }

    /// 查到了而且沒有失敗的
    fn found(&self, key: &K) -> Option<T> {
        self.known(key).1?.ok()
    }

    /// 下一次問就重查，查到之前先留著舊的：真的網站要好幾秒，清掉的話整頁空白，看不出剛才做成了沒有
    fn outdated(&self, key: &K) {
        if let Some(slot) = self.lock().get_mut(key) {
            (slot.loading, slot.at) = (false, None);
            slot.round += 1;
        }
    }

    /// 每一份都下一次問就重查：改了一個 MR，好幾個分支的總覽都可能寫著它
    fn all_outdated(&self) {
        for slot in self.lock().values_mut() {
            (slot.loading, slot.at) = (false, None);
            slot.round += 1;
        }
    }

    /// 同 [`Self::outdated`]，舊的也丟掉：會照著它動手的東西（合併前看到的那個 commit）不能是舊的
    fn forget(&self, key: &K) {
        self.outdated(key);
        if let Some(slot) = self.lock().get_mut(key) {
            slot.found = None;
        }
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

    use super::{FRESH, Lookup, Slot};
    use am_forge::Forge;

    #[test]
    fn asks_again_when_old_or_told_to() {
        let slot = |age: Duration| Slot { at: Instant::now().checked_sub(age), found: Some(Ok(1)), ..Slot::default() };
        assert!(Slot::<u8>::default().wants(FRESH, false));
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

    /// 作廢之後還看得到舊的，馬上可以重查；作廢之前問的晚到了也不蓋掉新的
    #[test]
    fn an_outdated_answer_shows_until_the_new_one_and_a_late_one_is_dropped() {
        let lookup = Lookup::<u8, u8>::default();
        let asked = |answer: Result<u8, String>| {
            let (send, receive) = mpsc::channel::<()>();
            lookup.refresh(&1, false, move || receive.recv().map_or(Ok(0), |()| answer));
            send
        };
        let settled = || {
            while lookup.known(&1).0 {
                thread::sleep(Duration::from_millis(5));
            }
        };
        asked(Ok(1)).send(()).unwrap();
        settled();
        lookup.outdated(&1);
        assert_eq!(lookup.known(&1), (false, Some(Ok(1))));
        let late = asked(Ok(2));
        assert_eq!(lookup.known(&1), (true, Some(Ok(1))));
        lookup.outdated(&1);
        asked(Ok(3)).send(()).unwrap();
        settled();
        late.send(()).unwrap();
        thread::sleep(Duration::from_millis(50));
        assert_eq!(lookup.known(&1), (false, Some(Ok(3))));
    }
}
