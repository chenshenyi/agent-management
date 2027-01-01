//! 網站給的答案留一份在磁碟上：重開 App 先看到上次的，不用等，也不必整批重問。
//! 存的是 `gh`、`glab` 印出來的原文；只有視窗背景查詢時用（[`recall`]、[`record`]），命令列每次都問網站。

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::iter;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use am_core::file;
use am_git::remote;
use serde::{Deserialize, Serialize};

use crate::wait;

/// 查到的東西多久後重查；使用者隨時可以按「重新整理」
pub const FRESH: Duration = Duration::from_mins(10);
/// 沒查到的多久後再試
pub const RETRY: Duration = Duration::from_mins(1);
/// 放多久就刪掉，也不再拿來用
const KEPT: Duration = Duration::from_hours(7 * 24);
/// 存檔的格式；改了就不認得舊的
const VERSION: u32 = 1;
/// 空的檔案，修改時間是上一次改網站上的東西的時候
const CHANGED: &str = "changed";
/// 決定問哪一台、哪個 repo 的環境變數
const ASKED: [&str; 3] = ["GITLAB_HOST", "GH_HOST", "GH_REPO"];

/// 放在哪個資料夾；沒指定（測試）時不留
static FOLDER: RwLock<Option<PathBuf>> = RwLock::new(None);

thread_local! {
    /// 這個執行緒正在做的那一次查詢
    static CURRENT: RefCell<Option<Arc<Round>>> = const { RefCell::new(None) };
}

/// 存檔留在 `folder`；整個行程共用
pub fn keep_in(folder: &Path) {
    *FOLDER.write().unwrap_or_else(PoisonError::into_inner) = Some(folder.to_path_buf());
}

fn folder() -> Option<PathBuf> {
    FOLDER.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// 刪掉放太久的
pub fn tidy() {
    if let Some(folder) = folder() {
        tidy_in(&folder);
    }
}

fn tidy_in(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let at = entry.metadata().and_then(|found| found.modified());
        if entry.file_name() != CHANGED && at.is_ok_and(|at| expired(at, KEPT)) {
            drop(fs::remove_file(entry.path()));
        }
    }
}

/// 在 `directory` 改過網站上的東西了：在這之前查到的都不能再用。命令列改的，開著的視窗也看得到
pub(crate) fn changing(directory: Option<&Path>) {
    if let Some(folder) = folder() {
        touch(&folder, directory);
    }
}

fn touch(folder: &Path, directory: Option<&Path>) {
    let own = directory.map(|directory| mark_in(folder, directory));
    for path in iter::once(folder.join(CHANGED)).chain(own) {
        drop(fs::create_dir_all(folder).and_then(|()| fs::write(path, [])));
    }
}

/// `directory` 那個 repo 自己的記號：很多 repo 一起列的（側欄）只重查改過的那一個
pub(crate) fn mark(directory: &Path) -> Option<PathBuf> {
    folder().map(|folder| mark_in(&folder, directory))
}

fn mark_in(folder: &Path, directory: &Path) -> PathBuf {
    place(folder, &repository(directory)).with_extension(CHANGED)
}

/// `at` 查到的，放了 `age` 就算舊；時鐘往回調過、看起來是未來的也算
fn expired(at: SystemTime, age: Duration) -> bool {
    at.elapsed().is_ok_and(|passed| passed >= age) || at > SystemTime::now()
}

/// `at` 查到的該不該重查：放了 `age`，或之後改過網站上的東西
#[must_use]
pub fn stale(at: SystemTime, age: Duration) -> bool {
    stale_by(folder().map(|folder| folder.join(CHANGED)).as_deref(), at, age)
}

/// 同 [`stale`]，只看一個 repo 的記號（[`mark`]）
pub(crate) fn stale_by(mark: Option<&Path>, at: SystemTime, age: Duration) -> bool {
    let changed = mark.and_then(|mark| fs::metadata(mark).and_then(|found| found.modified()).ok());
    changed.map_or_else(|| expired(at, age), |changed| outdone(at, age, changed))
}

/// 改完（`changed`）馬上問的不一定已經反映，過一下再問一次
fn outdone(at: SystemTime, age: Duration, changed: SystemTime) -> bool {
    at.duration_since(changed).map_or(true, |after| expired(at, if after < RETRY { age.min(RETRY) } else { age }))
}

/// 一次查詢：可能問好幾個問題、分在好幾個執行緒
#[derive(Debug)]
struct Round {
    folder: Option<PathBuf>,
    /// 只看存著的，不連網
    recalling: bool,
    /// 用到的存檔裡最舊的那個
    oldest: Mutex<Option<SystemTime>>,
    /// 有沒拿到的：沒存著，或網站沒回答
    missed: AtomicBool,
    /// 資料夾是哪個 repo
    places: Mutex<HashMap<PathBuf, String>>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    version: u32,
    /// 問的是什麼；檔名只是它的雜湊
    key: String,
    /// 什麼時候問的（Unix 毫秒）
    at: u64,
    /// `Err` 是網站明確說沒有或不給看（[`refused`]）
    answer: Result<String, String>,
}

/// 查到的東西
#[derive(Debug)]
pub struct Found<T> {
    pub answer: Result<T, String>,
    /// 什麼時候開始問的：問的途中改過的東西不一定在裡面
    pub at: SystemTime,
    /// 每個問題都有回答；不是的話早一點重查
    pub whole: bool,
}

/// 照 `look` 從存著的拼出上一次的結果，不連網；少了任何一份就是 `None`。時間是其中最舊的
pub fn recall<T>(look: impl FnOnce() -> Result<T, String>) -> Option<(T, SystemTime)> {
    recall_in(&folder()?, look)
}

fn recall_in<T>(folder: &Path, look: impl FnOnce() -> Result<T, String>) -> Option<(T, SystemTime)> {
    let round = Arc::new(Round::new(Some(folder.to_path_buf()), true));
    let answer = within(Some(Arc::clone(&round)), look).ok()?;
    let oldest = *round.oldest.lock().unwrap_or_else(PoisonError::into_inner);
    oldest.filter(|_| !round.missed.load(Ordering::Acquire)).map(|at| (answer, at))
}

/// 問網站，答案留著給 [`recall`]
pub fn record<T>(look: impl FnOnce() -> Result<T, String>) -> Found<T> {
    record_in(folder(), look)
}

fn record_in<T>(folder: Option<PathBuf>, look: impl FnOnce() -> Result<T, String>) -> Found<T> {
    let at = SystemTime::now();
    let round = Arc::new(Round::new(folder, false));
    let answer = within(Some(Arc::clone(&round)), look);
    Found { whole: answer.is_ok() && !round.missed.load(Ordering::Acquire), answer, at }
}

/// 查詢途中另開的執行緒要包這個，才算在同一次查詢裡
pub(crate) fn along<R>(work: impl FnOnce() -> R) -> impl FnOnce() -> R {
    let round = CURRENT.with_borrow(Clone::clone);
    move || within(round, work)
}

fn within<R>(round: Option<Arc<Round>>, work: impl FnOnce() -> R) -> R {
    /// 中途 panic 也要換回來：執行緒可能還會再用
    struct Restore(Option<Arc<Round>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.set(self.0.take());
        }
    }
    let _restore = Restore(CURRENT.replace(round));
    work()
}

/// 正在 [`recall`]：這時什麼都不能跑
pub(crate) fn offline() -> bool {
    CURRENT.with_borrow(|round| {
        let recalling = round.as_ref().filter(|one| one.recalling);
        recalling.inspect(|one| one.missed.store(true, Ordering::Release)).is_some()
    })
}

/// 問一個問題：照目前那一次查詢的做法
pub(crate) fn ask(command: Command, input: Option<String>, limit: Duration) -> Result<String, String> {
    let Some(round) = CURRENT.with_borrow(Clone::clone) else {
        return wait(command, input, limit);
    };
    let kept = round.folder.as_ref().map(|folder| {
        let key = round.key(&command, input.as_deref());
        (place(folder, &key), key)
    });
    if round.recalling {
        if let Some(entry) = kept.and_then(|(path, key)| read(&path, &key)) {
            let at = UNIX_EPOCH + Duration::from_millis(entry.at);
            round.used(at);
            return entry.answer;
        }
        // 沒存著：往下由 `wait` 記成沒拿到
        return wait(command, input, limit);
    }
    let at = SystemTime::now();
    let found = wait(command, input, limit);
    if found.as_ref().is_err_and(|problem| !refused(problem)) {
        round.missed.store(true, Ordering::Release);
    } else if let Some((path, key)) = kept {
        let at = at.duration_since(UNIX_EPOCH).map_or(0, |one| one.as_millis());
        let at = u64::try_from(at).unwrap_or_default();
        // 存不了就下次再問
        drop(file::write(&path, &Entry { version: VERSION, key, at, answer: found.clone() }));
    }
    found
}

/// 網站答了，答案是沒有或不給看：這個分支沒有 MR、帳號沒有權限。再問也一樣，跟連不上、沒登入不同
fn refused(problem: &str) -> bool {
    let limited = problem.to_lowercase().contains("rate limit");
    !limited && ["no pull requests found", "HTTP 404", "HTTP 403"].iter().any(|one| problem.contains(one))
}

fn place(folder: &Path, key: &str) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    folder.join(format!("{:016x}.json", hasher.finish()))
}

fn read(path: &Path, key: &str) -> Option<Entry> {
    let entry: Entry = file::read(path).ok().flatten()?;
    let usable = entry.version == VERSION && entry.key == key;
    (usable && !expired(UNIX_EPOCH + Duration::from_millis(entry.at), KEPT)).then_some(entry)
}

impl Round {
    fn new(folder: Option<PathBuf>, recalling: bool) -> Self {
        Self { folder, recalling, oldest: Mutex::default(), missed: AtomicBool::default(), places: Mutex::default() }
    }

    fn used(&self, at: SystemTime) {
        let mut oldest = self.oldest.lock().unwrap_or_else(PoisonError::into_inner);
        *oldest = Some(oldest.map_or(at, |one| one.min(at)));
    }

    /// 同一個 repo 的 worktree 問同一句話是同一份；換了 remote 就不是
    fn key(&self, command: &Command, input: Option<&str>) -> String {
        let place = command.get_current_dir().map_or_else(String::new, |directory| {
            let mut places = self.places.lock().unwrap_or_else(PoisonError::into_inner);
            places.entry(directory.to_path_buf()).or_insert_with(|| repository(directory)).clone()
        });
        let named = command.get_envs().filter(|(name, _)| ASKED.iter().any(|one| name == one));
        let named =
            named.map(|(name, value)| [name, value.unwrap_or_default()].map(|one| one.to_string_lossy()).join("="));
        let program = Path::new(command.get_program()).file_name().unwrap_or_default().to_string_lossy().into_owned();
        let arguments = command.get_args().map(|one| one.to_string_lossy().into_owned());
        let parts = [place, program].into_iter().chain(named).chain(arguments).chain(input.map(str::to_owned));
        parts.collect::<Vec<_>>().join("\n")
    }
}

fn repository(directory: &Path) -> String {
    let address = remote::web_url(directory).ok().flatten().unwrap_or_default();
    let folder = am_git::shared_folder(directory).unwrap_or_else(|| directory.to_path_buf());
    format!("{address} {}", folder.display())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, SystemTime};

    use super::{KEPT, along, ask, expired, mark_in, outdone, recall_in, record_in, refused, stale_by, tidy_in, touch};
    use crate::{TIMEOUT, execute};

    /// 每跑一次就在 `log` 多寫一行，並印出 `text`
    fn counted(directory: &Path, log: &Path, text: &str) -> Command {
        let mut command = Command::new("sh");
        command.current_dir(directory).args(["-c", "echo x >> \"$1\"; echo \"$2\"; [ \"$2\" != bad ]", "sh"]);
        command.arg(log).arg(text);
        command
    }

    fn times(log: &Path) -> usize {
        fs::read_to_string(log).map_or(0, |text| text.lines().count())
    }

    #[test]
    fn what_was_answered_comes_back_without_asking_again() {
        let root = tempfile::tempdir().unwrap();
        let (folder, log) = (root.path().join("kept"), root.path().join("log"));
        let look = |text: &'static str| {
            let (at, log) = (root.path().to_path_buf(), log.clone());
            move || ask(counted(&at, &log, text), None, TIMEOUT)
        };
        assert!(recall_in(&folder, look("a")).is_none(), "nothing kept yet");
        assert_eq!(times(&log), 0, "recalling never runs anything");
        let found = record_in(Some(folder.clone()), look("a"));
        assert_eq!((found.answer, found.whole), (Ok("a\n".to_owned()), true));
        let (answer, at) = recall_in(&folder, look("a")).unwrap();
        assert_eq!(answer, "a\n");
        // 存檔只記到毫秒
        assert!(found.at.duration_since(at).unwrap_or_default() < Duration::from_millis(2));
        assert!(recall_in(&folder, look("b")).is_none(), "a different question");
        assert_eq!(times(&log), 1);
        // 沒指定要不要留的查詢照常問，也不留
        look("b")().unwrap();
        assert!(recall_in(&folder, look("b")).is_none());
    }

    #[test]
    fn a_failure_is_not_kept_and_shows_that_something_is_missing() {
        let root = tempfile::tempdir().unwrap();
        let (folder, log) = (root.path().join("kept"), root.path().join("log"));
        let one = |text: &str| ask(counted(root.path(), &log, text), None, TIMEOUT);
        // 查詢自己吞掉了一個失敗
        let both = || Ok((one("a")?, one("bad").unwrap_or_default()));
        let found = record_in(Some(folder.clone()), both);
        assert!(found.answer.is_ok() && !found.whole);
        assert!(recall_in(&folder, both).is_none(), "half an answer is not shown");
        assert!(recall_in(&folder, || one("a")).is_some());
        assert!(!record_in(Some(folder), || one("bad")).whole);
    }

    /// 沒有 MR 的分支，`gh pr view` 是失敗：這也是答案，不然那個分支永遠每分鐘重問
    #[test]
    fn being_told_there_is_none_is_an_answer() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("kept");
        let look = |said: &'static str| {
            let mut command = Command::new("sh");
            command.current_dir(root.path()).args(["-c", "echo \"$1\" >&2; exit 1", "sh", said]);
            move || Ok(ask(command, None, TIMEOUT))
        };
        let none = "no pull requests found for branch \"main\"";
        assert!(record_in(Some(folder.clone()), look(none)).whole);
        assert_eq!(recall_in(&folder, look(none)).unwrap().0, Err(none.to_owned()));
        assert!(refused("gh: Not Found (HTTP 404)") && refused("glab: 403 Forbidden (HTTP 403)"));
        for failed in ["error connecting to api.github.com", "HTTP 401: Bad credentials", "HTTP 502"] {
            assert!(!refused(failed), "{failed}");
        }
        assert!(!refused("gh: API rate limit exceeded for user (HTTP 403)"));
    }

    #[test]
    fn threads_of_one_look_belong_to_it() {
        let root = tempfile::tempdir().unwrap();
        let (folder, log) = (root.path().join("kept"), root.path().join("log"));
        let look = || {
            thread::scope(|scope| {
                let other = scope.spawn(along(|| ask(counted(root.path(), &log, "b"), None, TIMEOUT)));
                Ok((ask(counted(root.path(), &log, "a"), None, TIMEOUT)?, other.join().unwrap()?))
            })
        };
        record_in(Some(folder.clone()), look).answer.unwrap();
        assert_eq!(recall_in(&folder, look).unwrap().0, ("a\n".to_owned(), "b\n".to_owned()));
        assert_eq!(times(&log), 2);
        // 另開的執行緒裡有沒存著的，整份就不算；送出東西的命令也不會跑
        let more = || {
            thread::scope(|scope| {
                drop(scope.spawn(along(|| execute(counted(root.path(), &log, "c"), None))).join());
                look()
            })
        };
        assert!(recall_in(&folder, more).is_none());
        assert_eq!(times(&log), 2);
    }

    #[test]
    fn worktrees_of_a_repo_share_what_was_answered() {
        let root = tempfile::tempdir().unwrap();
        let git = |directory: &Path, arguments: &[&str]| {
            let author = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
            let done = Command::new("git").arg("-C").arg(directory).args(author).args(arguments).output().unwrap();
            assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
        };
        let (main, linked) = (root.path().join("main"), root.path().join("linked"));
        fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "--quiet"]);
        git(&main, &["remote", "add", "origin", "https://github.com/o/r.git"]);
        git(&main, &["commit", "--quiet", "--allow-empty", "--no-verify", "-m", "a"]);
        git(&main, &["worktree", "add", "--quiet", "../linked"]);
        let (folder, log) = (root.path().join("kept"), root.path().join("log"));
        let look = |directory: &Path| ask(counted(directory, &log, "a"), None, TIMEOUT);
        record_in(Some(folder.clone()), || look(&main)).answer.unwrap();
        assert!(recall_in(&folder, || look(&linked)).is_some());
        git(&main, &["remote", "set-url", "origin", "https://github.com/o/other.git"]);
        assert!(recall_in(&folder, || look(&main)).is_none(), "another repo now");
    }

    #[test]
    fn old_answers_expire_and_so_do_those_before_a_change() {
        let now = SystemTime::now();
        let minute = Duration::from_secs(60);
        let ago = |age: Duration| now.checked_sub(age).unwrap();
        assert!(!expired(ago(minute), 2 * minute));
        assert!(expired(ago(2 * minute), 2 * minute));
        assert!(expired(now + minute, 2 * minute), "the clock was set back");
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("kept");
        let all = folder.join("changed");
        let [mine, other] = ["mine", "other"].map(|name| root.path().join(name));
        let stale = |mark: &Path| stale_by(Some(mark), ago(minute), 2 * minute);
        assert!(!stale(&all));
        touch(&folder, Some(&mine));
        assert!(stale(&all) && stale(&mark_in(&folder, &mine)));
        assert!(!stale(&mark_in(&folder, &other)), "another repo");
        // 改完馬上問的早一點再問，過一陣子才問的照常
        assert!(outdone(ago(minute), 9 * minute, ago(minute + minute / 2)));
        assert!(!outdone(ago(minute), 9 * minute, ago(3 * minute)));
        fs::remove_file(mark_in(&folder, &mine)).unwrap();

        let old = folder.join("old.json");
        fs::write(&old, "{}").unwrap();
        fs::write(folder.join("new.json"), "{}").unwrap();
        for path in [&old, &folder.join("changed")] {
            fs::File::options().write(true).open(path).unwrap().set_modified(ago(KEPT)).unwrap();
        }
        tidy_in(&folder);
        let mut left: Vec<_> = fs::read_dir(&folder).unwrap().map(|one| one.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["changed", "new.json"]);
    }
}
