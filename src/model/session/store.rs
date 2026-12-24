//! session 的狀態檔：每個 session 一個資料夾。使用中的行程持有 `run.lock`，行程結束時作業系統自動放開。

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::{Exit, Mode, Session, State, marks};
use am_chat::approval;
use am_core::file;
use am_core::locale::tr;
use am_core::lock::{self, Held};
use am_core::problem::{Outcome, Problem};
use am_core::trf;

const SESSIONS: &str = "sessions";
const MIGRATED: &str = "migrated";
const SESSION: &str = "session.json";
const EXIT: &str = "exit.json";
const HOLDER: &str = "holder.json";
const LOCK: &str = "run.lock";
const PENDING: &str = "pending.txt";
/// 額度用完、正在等的重置時間（Unix 秒）；只在 `run.lock` 被持有時有意義
const WAITING: &str = "waiting.json";
/// 這一輪要讓 claude 多能讀的資料夾（附件所在），一行一個
const ACCESS: &str = "access.txt";
pub const LOG: &str = "run.log";
/// `--output-format stream-json` 的輸出（一行一個事件，結果在最後）
pub const OUTPUT: &str = "run.json";
pub const PROMPT: &str = "prompt.txt";
const LOG_TAIL_LINES: usize = 20;
/// 找最後幾行時最多往回讀多少
const LOG_TAIL_BYTES: u64 = 64 * 1024;

const LOCK_ATTEMPTS: u32 = 20;
/// 有人拿著鎖、還沒寫下是誰時等多久
const HOLDER_ATTEMPTS: u32 = 50;
const HOLDER_STEP: Duration = Duration::from_millis(10);

fn in_use() -> Problem {
    Problem::Refused(tr("This session is in use").to_owned())
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Holder {
    pub mode: Mode,
    /// 無頭執行時也是行程群組編號
    pub pid: u32,
}

/// 持有期間其他行程不能使用這個 session
#[derive(Debug)]
pub struct Lease {
    holder: PathBuf,
    _lock: Held,
}

impl Drop for Lease {
    fn drop(&mut self) {
        // 放開鎖之前先刪：下一個拿到鎖、還沒寫自己的編號時，別人才不會讀到這個已經結束的行程
        drop(fs::remove_file(&self.holder));
    }
}

/// 一個 session 的檔案分三處放：`data` 是內容與回報，`state` 是執行記錄與鎖，`cache` 是每次啟動重寫的腳本與設定
#[derive(Debug, Clone)]
pub struct Store {
    data: PathBuf,
    state: PathBuf,
    cache: PathBuf,
    /// 讀過的 `session.json` 與 `exit.json`：視窗每秒重讀全部 session，檔案沒變（修改時間與大小一樣）就不必再開、再解析
    memo: Arc<Mutex<Memo>>,
}

/// 檔案的「版本」：修改時間加大小；每次寫入都是先寫暫存檔再 rename，一定會變
type Stamp = (SystemTime, u64);

#[derive(Debug, Default)]
struct Memo {
    sessions: HashMap<PathBuf, (Stamp, Session)>,
    exits: HashMap<PathBuf, (Stamp, Exit)>,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let found = fs::metadata(path).ok()?;
    Some((found.modified().ok()?, found.len()))
}

/// 檔案沒變就用記著的，變了才讀。檔案不在或讀不懂回傳 `None`（不記）
fn remembered<T: DeserializeOwned + Clone>(
    table: &mut HashMap<PathBuf, (Stamp, T)>,
    path: &Path,
) -> Outcome<Option<T>> {
    let Some(now) = stamp(path) else {
        table.remove(path);
        return Ok(None);
    };
    if let Some((then, value)) = table.get(path)
        && *then == now
    {
        return Ok(Some(value.clone()));
    }
    let read = file::read::<T>(path)?;
    if let Some(value) = &read {
        table.insert(path.to_path_buf(), (now, value.clone()));
    }
    Ok(read)
}

impl Store {
    /// 三個參數是本程式在各 XDG 位置底下的資料夾
    pub fn new(data: &Path, state: &Path, cache: &Path) -> Self {
        Self {
            data: data.join(SESSIONS),
            state: state.join(SESSIONS),
            cache: cache.join(SESSIONS),
            memo: Arc::default(),
        }
    }

    pub fn data_directory(&self, id: &str) -> PathBuf {
        self.data.join(id)
    }

    pub fn state_directory(&self, id: &str) -> PathBuf {
        self.state.join(id)
    }

    /// 資料夾不在就建
    pub fn cache_directory(&self, id: &str) -> Outcome<PathBuf> {
        let directory = self.cache.join(id);
        fs::create_dir_all(&directory).map_err(|error| Problem::io(tr("create"), &directory, &error))?;
        Ok(directory)
    }

    /// 舊版全部放在 data：執行記錄與結束碼搬到 state，鎖與每次重寫的腳本刪掉。只做一次
    pub fn migrate(&self) -> Outcome {
        let marker = self.state.with_file_name(MIGRATED);
        if marker.exists() || self.data == self.state {
            return Ok(());
        }
        let gone = |result: io::Result<()>, path: &Path| match result {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(Problem::io(tr("move"), path, &error)),
            _ => Ok(()),
        };
        for session in self.list()? {
            let old = self.data_directory(&session.id);
            let new = self.state_directory(&session.id);
            fs::create_dir_all(&new).map_err(|error| Problem::io(tr("create"), &new, &error))?;
            for name in [LOG, EXIT] {
                gone(fs::rename(old.join(name), new.join(name)), &old.join(name))?;
            }
            for name in [LOCK, HOLDER, "open.command", "settings.json", "settings-terminal.json"] {
                gone(fs::remove_file(old.join(name)), &old.join(name))?;
            }
        }
        let lock = self.data.with_file_name("workspace.lock");
        gone(fs::remove_file(&lock), &lock)?;
        if let Some(parent) = marker.parent() {
            fs::create_dir_all(parent).map_err(|error| Problem::io(tr("create"), parent, &error))?;
        }
        fs::write(&marker, "").map_err(|error| Problem::io(tr("write"), &marker, &error))
    }

    pub fn save(&self, session: &Session) -> Outcome {
        let directory = self.data_directory(&session.id);
        for one in [&directory, &self.state_directory(&session.id)] {
            fs::create_dir_all(one).map_err(|error| Problem::io(tr("create"), one, &error))?;
        }
        file::write(&directory.join(SESSION), session)
    }

    /// 全部的 session，新的在前
    pub fn list(&self) -> Outcome<Vec<Session>> {
        let entries = match fs::read_dir(&self.data) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(Problem::io(tr("read"), &self.data, &error)),
        };
        let mut sessions = Vec::new();
        let mut memo = self.memo.lock().unwrap_or_else(PoisonError::into_inner);
        for entry in entries {
            let entry = entry.map_err(|error| Problem::io(tr("read"), &self.data, &error))?;
            // 不是 session 資料夾的（例：Finder 的 .DS_Store）與讀不懂的略過，其他的照常列出
            if let Ok(Some(session)) = remembered(&mut memo.sessions, &entry.path().join(SESSION)) {
                sessions.push(session);
            }
        }
        sessions.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        Ok(sessions)
    }

    /// 用完整的 id 直接讀一個，不掃整個資料夾
    pub fn get(&self, id: &str) -> Outcome<Option<Session>> {
        file::read(&self.data_directory(id).join(SESSION))
    }

    /// 以 id 或唯一的 id 開頭找 session
    pub fn find(&self, prefix: &str) -> Outcome<Session> {
        // 本程式自己開的行程給的都是完整的 id
        if let Ok(Some(session)) = self.get(prefix)
            && !prefix.is_empty()
            && session.id == prefix
        {
            return Ok(session);
        }
        let mut matches = self.list()?.into_iter().filter(|session| session.id.starts_with(prefix));
        match (matches.next(), matches.next()) {
            (Some(session), None) if !prefix.is_empty() => Ok(session),
            (None, _) => Err(Problem::Refused(trf!("No session {prefix}", prefix))),
            _ => Err(Problem::Refused(trf!("{prefix} matches more than one session; type more of it", prefix))),
        }
    }

    /// 執行記錄的最後幾行；`--print` 的記錄只有最後回覆與錯誤訊息
    pub fn log_tail(&self, id: &str) -> String {
        file::tail(&self.state_directory(id).join(LOG), LOG_TAIL_LINES, LOG_TAIL_BYTES).join("\n")
    }

    pub fn append_log(&self, id: &str, line: &str) -> Outcome {
        let path = self.state_directory(id).join(LOG);
        File::options()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut file| writeln!(file, "{line}"))
            .map_err(|error| Problem::io(tr("write"), &path, &error))
    }

    pub fn waiting_until(&self, id: &str) -> Option<i64> {
        file::read(&self.state_directory(id).join(WAITING)).ok().flatten()
    }

    pub fn set_waiting(&self, id: &str, until: Option<i64>) -> Outcome {
        let path = self.state_directory(id).join(WAITING);
        let Some(until) = until else {
            return match fs::remove_file(&path) {
                Err(error) if error.kind() != ErrorKind::NotFound => Err(Problem::io(tr("delete"), &path, &error)),
                _ => Ok(()),
            };
        };
        file::write(&path, &until)
    }

    pub fn exit(&self, id: &str) -> Outcome<Option<Exit>> {
        let mut memo = self.memo.lock().unwrap_or_else(PoisonError::into_inner);
        remembered(&mut memo.exits, &self.state_directory(id).join(EXIT))
    }

    /// 最近一段是什麼時候結束的
    pub fn ended(&self, id: &str) -> Option<SystemTime> {
        marks::modified(&self.state_directory(id).join(EXIT))
    }

    /// 給人看的說明：背景執行拒絕了哪些動作、要怎麼處理；沒有被拒絕的動作是空的
    pub fn approval_notice(&self, id: &str) -> String {
        let denied = self.exit(id).ok().flatten().map_or_default(|one| one.denied);
        if denied.is_empty() {
            return String::new();
        }
        trf!(
            "Nobody can confirm things while it runs in the background, so these actions were denied:\n- {denied}\nPress “View in terminal” to take over and confirm them there.",
            denied = denied.join("\n- ")
        )
    }

    pub fn save_exit(&self, id: &str, exit: &Exit) -> Outcome {
        file::write(&self.state_directory(id).join(EXIT), exit)
    }

    pub fn access(&self, id: &str) -> Vec<PathBuf> {
        fs::read_to_string(self.data_directory(id).join(ACCESS))
            .unwrap_or_default()
            .lines()
            .map(PathBuf::from)
            .collect()
    }

    pub fn set_access(&self, id: &str, directories: &[PathBuf]) -> Outcome {
        let path = self.data_directory(id).join(ACCESS);
        let text: Vec<String> = directories.iter().map(|one| one.to_string_lossy().into_owned()).collect();
        let outcome = if text.is_empty() { fs::remove_file(&path) } else { fs::write(&path, text.join("\n")) };
        match outcome {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(Problem::io(tr("write"), &path, &error)),
            _ => Ok(()),
        }
    }

    /// 等終端機帶給 claude 的第一句話
    pub fn pending(&self, id: &str) -> Option<String> {
        fs::read_to_string(self.data_directory(id).join(PENDING)).ok()
    }

    pub fn set_pending(&self, id: &str, prompt: Option<&str>) -> Outcome {
        let path = self.data_directory(id).join(PENDING);
        let outcome = prompt.map_or_else(|| fs::remove_file(&path), |text| fs::write(&path, text));
        match outcome {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(Problem::io(tr("write"), &path, &error)),
            _ => Ok(()),
        }
    }

    /// 開始新一輪前清掉上一輪的結束紀錄
    pub fn clear_outcome(&self, id: &str) -> Outcome {
        let stale = [
            self.data_directory(id).join(PROMPT),
            self.state_directory(id).join(EXIT),
            self.state_directory(id).join(LOG),
            self.state_directory(id).join(OUTPUT),
            self.state_directory(id).join(WAITING),
        ];
        for path in stale {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(Problem::io(tr("delete"), &path, &error)),
            }
        }
        Ok(())
    }

    pub fn delete(&self, id: &str) -> Outcome {
        for directory in [self.data_directory(id), self.state_directory(id), self.cache.join(id)] {
            match fs::remove_dir_all(&directory) {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    return Err(Problem::io(tr("delete"), &directory, &error));
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn acquire(&self, id: &str, mode: Mode) -> Outcome<Lease> {
        let directory = self.state_directory(id);
        fs::create_dir_all(&directory).map_err(|error| Problem::io(tr("create"), &directory, &error))?;
        let path = directory.join(LOCK);
        let opened = File::options().create(true).truncate(false).write(true).open(&path);
        let lock = opened
            .and_then(|file| Held::acquire(file, LOCK_ATTEMPTS))
            .map_err(|error| Problem::io(tr("lock"), &path, &error))?
            .ok_or_else(in_use)?;
        let lease = Lease { holder: directory.join(HOLDER), _lock: lock };
        file::write(&lease.holder, &Holder { mode, pid: process::id() })?;
        Ok(lease)
    }

    /// 被強制結束的行程來不及刪掉自己的編號，替它刪；已經有人接著用就不動
    pub fn clear_holder(&self, id: &str) {
        drop(self.acquire(id, Mode::Headless));
    }

    pub fn holder(&self, id: &str) -> Outcome<Option<Holder>> {
        let path = self.state_directory(id).join(LOCK);
        let failed = |error| Problem::io(tr("lock"), &path, &error);
        // 沒有鎖檔就是沒人用過。每個 session 每秒都查，只讀不建
        let lock = match File::open(&path) {
            Ok(lock) => lock,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(failed(error)),
        };
        for _ in 0..HOLDER_ATTEMPTS {
            if !lock::is_held(&lock).map_err(failed)? {
                return Ok(None);
            }
            let found = file::read(&self.state_directory(id).join(HOLDER))?;
            if found.is_some() {
                return Ok(found);
            }
            // 剛拿到鎖，馬上會寫；不能當成沒人用
            thread::sleep(HOLDER_STEP);
        }
        Err(in_use())
    }

    pub fn state(&self, id: &str) -> Outcome<State> {
        let holder = self.holder(id)?.map(|holder| holder.mode);
        let exit = self.exit(id)?;
        let state = State::derive(holder, exit.as_ref());
        // 沒給過背景任務就沒有「中斷」可言
        let idle = state == State::Interrupted && exit.is_none() && !self.data_directory(id).join(PROMPT).exists();
        if state == State::Running && self.waiting_until(id).is_some() {
            return Ok(State::WaitingLimit);
        }
        if state == State::Running && self.state_directory(id).join(approval::ASK).exists() {
            return Ok(State::Asking);
        }
        Ok(if idle { State::Idle } else { state })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::thread;
    use std::time::Duration;

    use super::{HOLDER, PROMPT, Store};
    use crate::model::session::{Mode, Session, State};

    #[test]
    fn stray_and_broken_entries_do_not_hide_other_sessions() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path(), root.path(), root.path());
        let good = Session {
            version: 3,
            id: "good".to_owned(),
            title: String::new(),
            directory: root.path().to_path_buf(),
            created_at: String::new(),
            ..Session::default()
        };
        store.save(&good).unwrap();
        fs::write(root.path().join("sessions/.DS_Store"), "x").unwrap();
        fs::create_dir_all(store.data_directory("broken")).unwrap();
        fs::write(store.data_directory("broken").join("session.json"), "{").unwrap();
        assert_eq!(store.list().unwrap(), [good]);
    }

    #[test]
    fn a_session_from_the_previous_version_still_loads() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path(), root.path(), root.path());
        fs::create_dir_all(store.data_directory("old")).unwrap();
        let text = r#"{"version":8,"id":"old","title":"t","directory":"/x","created_at":"c","model":"haiku"}"#;
        fs::write(store.data_directory("old").join("session.json"), text).unwrap();
        let found = store.get("old").unwrap().unwrap();
        assert_eq!((found.model.as_deref(), found.permission_mode, found.output_style), (Some("haiku"), None, None));
    }

    #[test]
    fn old_layout_is_moved_once() {
        let root = tempfile::tempdir().unwrap();
        let [data, state, cache] = ["data", "state", "cache"].map(|name| root.path().join(name));
        let store = Store::new(&data, &state, &cache);
        let old = data.join("sessions/one");
        fs::create_dir_all(&old).unwrap();
        let session = Session {
            version: 3,
            id: "one".to_owned(),
            title: String::new(),
            directory: root.path().to_path_buf(),
            created_at: String::new(),
            ..Session::default()
        };
        fs::write(old.join("session.json"), serde_json::to_vec(&session).unwrap()).unwrap();
        for name in ["run.log", "exit.json", "run.lock", "holder.json", "open.command", "settings-terminal.json"] {
            fs::write(old.join(name), "{}").unwrap();
        }
        fs::write(data.join("workspace.lock"), "").unwrap();

        store.migrate().unwrap();
        let left: Vec<_> = fs::read_dir(&old).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(left, ["session.json"]);
        assert!(store.state_directory("one").join("exit.json").is_file());
        assert!(!data.join("workspace.lock").exists());
        fs::write(old.join("run.lock"), "").unwrap();
        store.migrate().unwrap();
        assert!(old.join("run.lock").exists(), "第二次不再掃");
    }

    #[test]
    fn a_new_owner_is_waited_for_and_never_mistaken_for_the_last_one() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path(), root.path(), root.path());
        let holder = store.state_directory("one").join(HOLDER);
        drop(store.acquire("one", Mode::Terminal).unwrap());
        assert!(!holder.exists(), "放開之後不留上一個行程的編號");
        // 被強制結束的留下了編號
        fs::write(&holder, r#"{"mode":"headless","pid":1}"#).unwrap();
        store.clear_holder("one");
        assert!(!holder.exists());

        // 拿到鎖、還沒寫下是誰
        let lease = store.acquire("one", Mode::Terminal).unwrap();
        let written = fs::read(&holder).unwrap();
        fs::remove_file(&holder).unwrap();
        let writing = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            fs::write(holder, written).unwrap();
        });
        assert_eq!(store.holder("one").unwrap().unwrap().mode, Mode::Terminal);
        writing.join().unwrap();
        // 有人在用時不動他的
        store.clear_holder("one");
        assert!(store.holder("one").unwrap().is_some());
        drop(lease);
        assert!(store.holder("one").unwrap().is_none());
    }

    #[test]
    fn a_whole_id_is_found_without_reading_the_others() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path(), root.path(), root.path());
        for id in ["ab", "abc", "b"] {
            store.save(&Session { id: id.to_owned(), ..Session::default() }).unwrap();
        }
        assert_eq!(store.find("ab").unwrap().id, "ab", "完整的 id 不算開頭相同");
        assert_eq!(store.find("abc").unwrap().id, "abc");
        for unclear in ["", "a", "x", "../sessions/b"] {
            assert!(store.find(unclear).is_err(), "{unclear}");
        }
    }

    #[test]
    fn lease_marks_session_in_use_until_dropped() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path(), root.path(), root.path());
        fs::create_dir_all(store.data_directory("one")).unwrap();
        let lease = store.acquire("one", Mode::Headless).unwrap();
        assert_eq!(store.state("one").unwrap(), State::Running);
        assert!(store.acquire("one", Mode::Terminal).is_err());
        drop(lease);
        assert_eq!(store.state("one").unwrap(), State::Idle);
        fs::write(store.data_directory("one").join(PROMPT), "x").unwrap();
        assert_eq!(store.state("one").unwrap(), State::Interrupted);
    }
}
