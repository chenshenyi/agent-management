//! 連網查的東西：在背景查、查到了記著，過一段時間才重查（[`am_forge::cache`]）。
//! 剛開 App 時先給磁碟上存著的，太舊的同時在背景重查；重查失敗就留著上一次的，另外說原因。

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::Key;
use am_core::time::ago;
use am_forge::cache::{self, FRESH, RETRY};
use am_git::sync;
use am_plugin::Response;

/// 剛推上去多久之內要查得勤：網站過一下才開始跑檢查
const STARTING: Duration = Duration::from_secs(120);

/// 還在查，與上次查到的
pub(super) type Known<T> = (bool, Option<Result<T, String>>);

#[derive(Debug)]
struct Slot<T> {
    loading: bool,
    /// 上一次問的時候；`None` 是還沒問過或已經作廢
    at: Option<SystemTime>,
    /// `found` 是什麼時候的
    seen: Option<SystemTime>,
    found: Option<Result<T, String>>,
    /// 最近一次沒問到的原因；`found` 是更早的
    problem: Option<String>,
    /// 最近一次有的問題沒有回答
    partial: bool,
    /// 第幾次問的：問的途中作廢的，回來時不算數
    round: u32,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self { loading: false, at: None, seen: None, found: None, problem: None, partial: false, round: 0 }
    }
}

impl<T> Slot<T> {
    /// 要不要（再）查：沒查過、放太久，或使用者要重查
    fn wants(&self, age: Duration, force: bool) -> bool {
        let failed = self.problem.is_some() || matches!(self.found, Some(Err(_)));
        let age = match (failed, self.partial) {
            (true, _) => RETRY,
            (false, true) => age.min(RETRY),
            (false, false) => age,
        };
        !self.loading && (force || self.at.is_none_or(|at| cache::stale(at, age)))
    }

    /// 該查的話記成正在查，回傳是第幾次、上一次是什麼時候問的
    fn start(&mut self, age: Duration, force: bool) -> Option<(u32, Option<SystemTime>)> {
        self.wants(age, force).then(|| {
            self.loading = true;
            self.round += 1;
            (self.round, self.at)
        })
    }

    const fn outdated(&mut self) {
        (self.loading, self.at) = (false, None);
        self.round += 1;
    }

    /// 放進查到的；沒查到時留著上一次的
    fn put(&mut self, found: cache::Found<T>) {
        (self.at, self.partial) = (Some(found.at), !found.whole);
        match (found.answer, &self.found) {
            (Err(problem), Some(Ok(_))) => self.problem = Some(problem),
            (answer, _) => (self.found, self.seen, self.problem) = (Some(answer), Some(found.at), None),
        }
    }
}

/// 存著的（`at` 問的）要不要用：第一次問，或比手上的還新（同一個 repo 的別的 worktree 剛問過）。
/// 手上的是 `before` 問的；沒問到的那一次也算，不然舊的存檔會被當成重試成功
fn adopts(round: u32, before: Option<SystemTime>, at: SystemTime) -> bool {
    round == 1 || before.is_some_and(|before| at > before)
}

/// 同一個只有一份在查
#[derive(Debug)]
pub(super) struct Lookup<T, K = Key>(Arc<Mutex<HashMap<K, Slot<T>>>>);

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
    pub(super) fn refresh(&self, key: &K, force: bool, look: impl Fn() -> Result<T, String> + Send + 'static) {
        self.refresh_within(key, FRESH, force, look);
    }

    /// 同 [`Self::refresh`]，多舊算舊由呼叫的決定
    pub(super) fn refresh_within(
        &self,
        key: &K,
        age: Duration,
        force: bool,
        look: impl Fn() -> Result<T, String> + Send + 'static,
    ) {
        let Some((round, before)) = self.start(key, age, force) else {
            return;
        };
        // 作廢的（`before` 是 `None`）一定問網站：存著的可能是推送之前的
        let recalls = round == 1 || (!force && before.is_some());
        let (this, key) = (self.clone(), key.clone());
        drop(thread::spawn(move || {
            let kept = recalls.then(|| cache::recall(&look)).flatten();
            if let Some((answer, at)) = kept.filter(|(_, at)| adopts(round, before, *at)) {
                let enough = !force && !cache::stale(at, age);
                if enough || round == 1 {
                    this.settle(&key, round, |slot| {
                        slot.put(cache::Found { answer: Ok(answer), at, whole: true });
                        slot.loading = !enough;
                    });
                }
                if enough {
                    return;
                }
            }
            let found = cache::record(&look);
            this.settle(&key, round, |slot| {
                slot.put(found);
                slot.loading = false;
            });
        }));
    }

    /// 會照著它動手的東西（合併前看到的那個 commit）：不看存著的，沒問到也不拿舊的充數
    pub(super) fn refresh_live(&self, key: &K, force: bool, look: impl FnOnce() -> Result<T, String> + Send + 'static) {
        let Some((round, _)) = self.start(key, RETRY, force) else {
            return;
        };
        let (this, key) = (self.clone(), key.clone());
        drop(thread::spawn(move || {
            let at = SystemTime::now();
            let answer = look();
            this.settle(&key, round, |slot| {
                slot.found = None;
                slot.put(cache::Found { answer, at, whole: true });
                slot.loading = false;
            });
        }));
    }

    fn start(&self, key: &K, age: Duration, force: bool) -> Option<(u32, Option<SystemTime>)> {
        self.lock().entry(key.clone()).or_default().start(age, force)
    }

    /// 途中作廢的不算數
    fn settle(&self, key: &K, round: u32, put: impl FnOnce(&mut Slot<T>)) {
        if let Some(slot) = self.lock().get_mut(key).filter(|slot| slot.round == round) {
            put(slot);
        }
    }

    pub(super) fn known(&self, key: &K) -> Known<T> {
        self.lock().get(key).map_or((false, None), |slot| (slot.loading, slot.found.clone()))
    }

    /// 每一份查到了而且沒有失敗的
    pub(super) fn every(&self) -> Vec<(K, T)> {
        let slots = self.lock();
        slots.iter().filter_map(|(key, slot)| Some((key.clone(), slot.found.clone()?.ok()?))).collect()
    }

    /// 查到了而且沒有失敗的
    pub(super) fn found(&self, key: &K) -> Option<T> {
        self.known(key).1?.ok()
    }

    /// 看到的是上一次的、最近一次沒問到時，原因
    pub(super) fn problem(&self, key: &K) -> Option<String> {
        self.lock().get(key)?.problem.clone()
    }

    /// 標題右邊寫看到的是多久以前的；重查沒成功時說原因
    pub(super) fn tell(&self, key: &K, response: &mut Response) {
        response.lines.extend(self.problem(key));
        response.summary = self.seen(key).map_or_else(String::new, ago);
    }

    /// 看到的是什麼時候的（Unix 秒）
    pub(super) fn seen(&self, key: &K) -> Option<i64> {
        let seen = self.lock().get(key).filter(|slot| matches!(slot.found, Some(Ok(_))))?.seen?;
        i64::try_from(seen.duration_since(UNIX_EPOCH).ok()?.as_secs()).ok()
    }

    /// 下一次問就重查，查到之前先留著舊的：真的網站要好幾秒，清掉的話整頁空白，看不出剛才做成了沒有
    pub(super) fn outdated(&self, key: &K) {
        if let Some(slot) = self.lock().get_mut(key) {
            slot.outdated();
        }
    }

    /// 每一份都下一次問就重查：改了一個 MR，好幾個分支的總覽都可能寫著它
    pub(super) fn all_outdated(&self) {
        self.lock().values_mut().for_each(Slot::outdated);
    }

    /// 同 [`Self::outdated`]，舊的也丟掉：會照著它動手的東西不能是舊的
    pub(super) fn forget(&self, key: &K) {
        self.outdated(key);
        if let Some(slot) = self.lock().get_mut(key) {
            slot.found = None;
        }
    }
}

#[cfg(test)]
impl<T: Clone + Send + 'static, K: Clone + Eq + Hash + Send + 'static> Lookup<T, K> {
    /// 當作剛查到
    pub(super) fn put(&self, key: K, answer: Result<T, String>) {
        let mut slot = Slot::default();
        slot.put(cache::Found { answer, at: SystemTime::now(), whole: true });
        self.lock().insert(key, slot);
    }
}

/// 看著的分支推上去了沒有：推了就不等過期，網站上的檢查也才剛要開始
#[derive(Debug, Default)]
pub(super) struct Pushes(HashMap<Key, Pushed>);

#[derive(Debug)]
struct Pushed {
    commit: Option<String>,
    /// 看到它變的時候
    at: Option<Instant>,
}

impl Pushes {
    /// 推上去的跟上次看到的不一樣；在終端機推的也算
    pub(super) fn moved(&mut self, key: &Key) -> bool {
        let commit = sync::pushed(&key.0, &key.2);
        let Some(known) = self.0.get_mut(key) else {
            self.0.insert(key.clone(), Pushed { commit, at: None });
            return false;
        };
        let moved = known.commit != commit;
        if moved {
            *known = Pushed { commit, at: Some(Instant::now()) };
        }
        moved
    }

    pub(super) fn recent(&self, key: &Key) -> bool {
        self.0.get(key).and_then(|one| one.at).is_some_and(|at| at.elapsed() < STARTING)
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, SystemTime};

    use super::{FRESH, Lookup, Pushes, RETRY, Slot, adopts};
    use am_forge::Forge;
    use am_plugin::Response;

    fn settled(lookup: &Lookup<u8, u8>) {
        while lookup.known(&1).0 {
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn asks_again_when_old_or_told_to() {
        let slot =
            |age: Duration| Slot { at: SystemTime::now().checked_sub(age), found: Some(Ok(1)), ..Slot::default() };
        assert!(Slot::<u8>::default().wants(FRESH, false));
        assert!(!slot(Duration::ZERO).wants(FRESH, false));
        assert!(slot(Duration::ZERO).wants(FRESH, true));
        assert!(!slot(RETRY).wants(FRESH, false));
        assert!(slot(FRESH).wants(FRESH, false));
        assert!(!Slot { loading: true, ..slot(FRESH) }.wants(FRESH, true), "one question at a time");
        // 沒問到的、只問到一部分的早一點再試；檢查在跑時本來就更勤
        assert!(Slot { problem: Some(String::new()), ..slot(RETRY) }.wants(FRESH, false));
        assert!(Slot { found: Some(Err(String::new())), ..slot(RETRY) }.wants(FRESH, false));
        assert!(Slot { partial: true, ..slot(RETRY) }.wants(FRESH, false));
        let active = Duration::from_secs(10);
        assert!(Slot { partial: true, ..slot(active) }.wants(active, false));
        assert!(!Slot { problem: Some(String::new()), ..slot(active) }.wants(active, false));
    }

    #[test]
    fn what_is_kept_is_used_first_and_then_only_when_it_is_newer() {
        let (earlier, now) = (SystemTime::now().checked_sub(RETRY), SystemTime::now());
        assert!(adopts(1, None, now));
        assert!(adopts(2, earlier, now), "another worktree asked in the meantime");
        assert!(!adopts(2, Some(now), earlier.unwrap()), "a failed reload still has to be tried again");
        assert!(!adopts(2, None, now), "outdated by a push");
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
            lookup.refresh(&1, false, move || receive.recv().map_or(Ok(0), |()| answer.clone()));
            send
        };
        asked(Ok(1)).send(()).unwrap();
        settled(&lookup);
        lookup.outdated(&1);
        assert_eq!(lookup.known(&1), (false, Some(Ok(1))));
        let late = asked(Ok(2));
        assert_eq!(lookup.known(&1), (true, Some(Ok(1))));
        lookup.outdated(&1);
        asked(Ok(3)).send(()).unwrap();
        settled(&lookup);
        late.send(()).unwrap();
        thread::sleep(Duration::from_millis(50));
        assert_eq!(lookup.known(&1), (false, Some(Ok(3))));
    }

    #[test]
    fn a_failed_reload_keeps_what_was_there_and_says_why() {
        let lookup = Lookup::<u8, u8>::default();
        let told = || {
            let mut response = Response::default();
            lookup.tell(&1, &mut response);
            (response.summary, response.lines)
        };
        lookup.refresh(&1, false, || Err("offline".to_owned()));
        settled(&lookup);
        assert_eq!(lookup.known(&1).1, Some(Err("offline".to_owned())));
        assert_eq!(told(), (String::new(), Vec::new()), "the caller shows it instead of the content");
        lookup.refresh(&1, true, || Ok(1));
        settled(&lookup);
        assert_eq!(told(), ("just now".to_owned(), Vec::new()));
        lookup.refresh(&1, true, || Err("offline".to_owned()));
        settled(&lookup);
        assert_eq!(lookup.found(&1), Some(1));
        assert_eq!(told(), ("just now".to_owned(), vec!["offline".to_owned()]));
        // 會照著它動手的不留舊的
        lookup.refresh_live(&1, true, || Err("offline".to_owned()));
        settled(&lookup);
        assert_eq!(lookup.known(&1).1, Some(Err("offline".to_owned())));
    }

    #[test]
    fn a_push_from_anywhere_is_noticed_once() {
        let root = tempfile::tempdir().unwrap();
        let git = |directory: &Path, arguments: &[&str]| {
            let author = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
            let done = Command::new("git").arg("-C").arg(directory).args(author).args(arguments).output().unwrap();
            assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
        };
        git(root.path(), &["init", "--quiet", "--bare", "remote.git"]);
        git(root.path(), &["init", "--quiet", "--initial-branch=main", "repo"]);
        let top = root.path().join("repo");
        let commit = || git(&top, &["commit", "--quiet", "--allow-empty", "--no-verify", "-m", "a"]);
        git(&top, &["remote", "add", "origin", "../remote.git"]);
        commit();
        let key = (top.clone(), Forge::GitHub, "main".to_owned());
        let mut pushes = Pushes::default();
        assert!(!pushes.moved(&key) && !pushes.recent(&key), "the first look is not a push");
        git(&top, &["push", "--quiet", "--no-verify", "origin", "main"]);
        assert!(pushes.moved(&key) && pushes.recent(&key));
        commit();
        assert!(!pushes.moved(&key), "not pushed yet");
    }
}
