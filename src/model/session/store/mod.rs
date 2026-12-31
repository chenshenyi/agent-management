//! session 的狀態檔：每個 session 一個資料夾。使用中的行程持有 `run.lock`，行程結束時作業系統自動放開。

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use uuid::fmt::Hyphenated;

mod memo;
#[cfg(test)]
mod tests;

use self::memo::{Memo, remembered};
use super::{Exit, Mode, Session, State, hooked, marks};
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

/// 檔案或資料夾本來就不在不算失敗
fn or_missing(result: io::Result<()>, action: &str, path: &Path) -> Outcome {
    match result {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(Problem::io(action, path, &error)),
        _ => Ok(()),
    }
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
        let gone = |result, path: &Path| or_missing(result, tr("move"), path);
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
        // 完整的 UUID 不會是別的 id 的開頭：直接讀不到就是沒有，不必掃
        if prefix.len() == Hyphenated::LENGTH && Uuid::try_parse(prefix).is_ok() {
            return Err(Problem::Refused(trf!("No session {prefix}", prefix)));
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
            return or_missing(fs::remove_file(&path), tr("delete"), &path);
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
            "Nobody can confirm things while it runs in the background, so these actions were denied:\n- {denied}\nChoose “View in terminal” in the “⋯” menu at the top to take over and confirm them there.",
            denied = denied.join("\n- ")
        )
    }

    /// `notice` 後面另起一段，寫背景執行時使用者的 hook 擋下了哪些動作；沒有的照原樣
    pub fn with_hook_notice(&self, id: &str, notice: String) -> String {
        let blocked = hooked::notice(&self.exit(id).ok().flatten().map_or_default(|one| one.hooked));
        [notice, blocked].into_iter().filter(|one| !one.is_empty()).collect::<Vec<_>>().join("\n\n")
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
        or_missing(outcome, tr("write"), &path)
    }

    /// 等終端機帶給 claude 的第一句話
    pub fn pending(&self, id: &str) -> Option<String> {
        fs::read_to_string(self.data_directory(id).join(PENDING)).ok()
    }

    pub fn set_pending(&self, id: &str, prompt: Option<&str>) -> Outcome {
        let path = self.data_directory(id).join(PENDING);
        let outcome = prompt.map_or_else(|| fs::remove_file(&path), |text| fs::write(&path, text));
        or_missing(outcome, tr("write"), &path)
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
            or_missing(fs::remove_file(&path), tr("delete"), &path)?;
        }
        Ok(())
    }

    pub fn delete(&self, id: &str) -> Outcome {
        for directory in [self.data_directory(id), self.state_directory(id), self.cache.join(id)] {
            or_missing(fs::remove_dir_all(&directory), tr("delete"), &directory)?;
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

    /// 從什麼時候開始是這個狀態；沒執行過的是建立的時間（不在這裡，回傳 `None`）
    pub fn since(&self, id: &str, state: State) -> Option<SystemTime> {
        let file = match state {
            State::Running | State::InTerminal => HOLDER,
            State::WaitingLimit => WAITING,
            State::Asking => approval::ASK,
            State::Planned | State::Done | State::NeedsApproval | State::Failed => EXIT,
            // 中途被結束的沒有結束紀錄，最後一次動到的是執行記錄
            State::Interrupted => {
                return self.ended(id).or_else(|| marks::modified(&self.state_directory(id).join(LOG)));
            }
            State::Idle => return self.ended(id),
        };
        marks::modified(&self.state_directory(id).join(file))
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
