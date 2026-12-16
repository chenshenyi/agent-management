//! session 的狀態檔：每個 session 一個資料夾。使用中的行程持有 `run.lock`，行程結束時作業系統自動放開。

use std::fs::{self, File, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process;
use std::thread;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::{Exit, Mode, Session, State, report::Delivery};
use crate::system::problem::{Outcome, Problem};

const SESSION: &str = "session.json";
const DELIVERY: &str = "result.json";
const EXIT: &str = "exit.json";
const HOLDER: &str = "holder.json";
const LOCK: &str = "run.lock";
const PENDING: &str = "pending.txt";
pub const LOG: &str = "run.log";
pub const PROMPT: &str = "prompt.txt";
const LOG_TAIL_LINES: usize = 20;

/// 別的行程查狀態時會短暫鎖住檔案，取得鎖要重試
const LOCK_ATTEMPTS: u32 = 20;
const LOCK_RETRY: Duration = Duration::from_millis(25);

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Holder {
    pub mode: Mode,
    /// 無頭執行時也是行程群組編號
    pub pid: u32,
}

/// 持有期間其他行程不能使用這個 session
#[derive(Debug)]
pub struct Lease {
    _lock: File,
}

#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub const fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn directory(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    pub fn save(&self, session: &Session) -> Outcome {
        let directory = self.directory(&session.id);
        fs::create_dir_all(&directory).map_err(|error| Problem::io("建立", &directory, &error))?;
        write_json(&directory.join(SESSION), session)
    }

    /// 全部的 session，新的在前
    pub fn list(&self) -> Outcome<Vec<Session>> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(Problem::io("讀取", &self.root, &error)),
        };
        let mut sessions = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| Problem::io("讀取", &self.root, &error))?;
            if let Some(session) = read_json::<Session>(&entry.path().join(SESSION))? {
                sessions.push(session);
            }
        }
        sessions.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        Ok(sessions)
    }

    /// 以 id 或唯一的 id 開頭找 session
    pub fn find(&self, prefix: &str) -> Outcome<Session> {
        let mut matches = self.list()?.into_iter().filter(|session| session.id.starts_with(prefix));
        match (matches.next(), matches.next()) {
            (Some(session), None) if !prefix.is_empty() => Ok(session),
            (None, _) => Err(Problem::Refused(format!("沒有 session {prefix}"))),
            _ => Err(Problem::Refused(format!("{prefix} 對到不只一個 session，請打長一點"))),
        }
    }

    pub fn delivery(&self, id: &str) -> Outcome<Option<Delivery>> {
        read_json(&self.directory(id).join(DELIVERY))
    }

    pub fn save_delivery(&self, id: &str, delivery: &Delivery) -> Outcome {
        write_json(&self.directory(id).join(DELIVERY), delivery)
    }

    /// 執行記錄的最後幾行；`--print` 的記錄只有最後回覆與錯誤訊息
    pub fn log_tail(&self, id: &str) -> String {
        let bytes = fs::read(self.directory(id).join(LOG)).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        let mut lines: Vec<&str> = text.lines().rev().take(LOG_TAIL_LINES).collect();
        lines.reverse();
        lines.join("\n")
    }

    pub fn exit(&self, id: &str) -> Outcome<Option<Exit>> {
        read_json(&self.directory(id).join(EXIT))
    }

    pub fn save_exit(&self, id: &str, exit: &Exit) -> Outcome {
        write_json(&self.directory(id).join(EXIT), exit)
    }

    /// 等終端機帶給 claude 的第一句話
    pub fn pending(&self, id: &str) -> Option<String> {
        fs::read_to_string(self.directory(id).join(PENDING)).ok()
    }

    pub fn set_pending(&self, id: &str, prompt: Option<&str>) -> Outcome {
        let path = self.directory(id).join(PENDING);
        let outcome = prompt.map_or_else(|| fs::remove_file(&path), |text| fs::write(&path, text));
        match outcome {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(Problem::io("寫入", &path, &error)),
            _ => Ok(()),
        }
    }

    /// 開始新一輪前清掉上一輪的回報與結束紀錄
    pub fn clear_outcome(&self, id: &str) -> Outcome {
        for name in [DELIVERY, EXIT, LOG, PROMPT] {
            let path = self.directory(id).join(name);
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(Problem::io("刪除", &path, &error)),
            }
        }
        Ok(())
    }

    pub fn delete(&self, id: &str) -> Outcome {
        let directory = self.directory(id);
        fs::remove_dir_all(&directory).map_err(|error| Problem::io("刪除", &directory, &error))
    }

    fn lock_file(&self, id: &str) -> Outcome<File> {
        let path = self.directory(id).join(LOCK);
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|error| Problem::io("開啟", &path, &error))
    }

    pub fn acquire(&self, id: &str, mode: Mode) -> Outcome<Lease> {
        let lock = self.lock_file(id)?;
        for _ in 0..LOCK_ATTEMPTS {
            match lock.try_lock() {
                Ok(()) => {
                    write_json(&self.directory(id).join(HOLDER), &Holder { mode, pid: process::id() })?;
                    return Ok(Lease { _lock: lock });
                }
                Err(TryLockError::WouldBlock) => thread::sleep(LOCK_RETRY),
                Err(TryLockError::Error(error)) => return Err(Problem::io("鎖定", &self.directory(id), &error)),
            }
        }
        Err(Problem::Refused("這個 session 正在使用中".to_owned()))
    }

    pub fn holder(&self, id: &str) -> Outcome<Option<Holder>> {
        match self.lock_file(id)?.try_lock_shared() {
            Ok(()) => Ok(None),
            Err(TryLockError::WouldBlock) => read_json(&self.directory(id).join(HOLDER)),
            Err(TryLockError::Error(error)) => Err(Problem::io("鎖定", &self.directory(id), &error)),
        }
    }

    pub fn state(&self, id: &str) -> Outcome<State> {
        let holder = self.holder(id)?.map(|holder| holder.mode);
        let state = State::derive(holder, self.delivery(id)?.as_ref(), self.exit(id)?.as_ref());
        // 沒給過背景任務就沒有「中斷」可言
        let idle = state == State::Interrupted && !self.directory(id).join(PROMPT).exists();
        Ok(if idle { State::Idle } else { state })
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Outcome<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|error| Problem::io("解析", path, &error)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Problem::io("讀取", path, &error)),
    }
}

/// 先寫暫存檔再 rename，讀的一方不會看到寫一半的內容
fn write_json(path: &Path, value: &impl Serialize) -> Outcome {
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| Problem::io("序列化", path, &error))?;
    let temporary = path.with_extension(format!("{}.partial", process::id()));
    fs::write(&temporary, bytes).map_err(|error| Problem::io("寫入", &temporary, &error))?;
    fs::rename(&temporary, path).map_err(|error| Problem::io("寫入", path, &error))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{PROMPT, Store};
    use crate::model::session::{Mode, State};

    #[test]
    fn lease_marks_session_in_use_until_dropped() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path().to_path_buf());
        fs::create_dir_all(store.directory("one")).unwrap();
        let lease = store.acquire("one", Mode::Headless).unwrap();
        assert_eq!(store.state("one").unwrap(), State::Running);
        assert!(store.acquire("one", Mode::Terminal).is_err());
        drop(lease);
        assert_eq!(store.state("one").unwrap(), State::Idle);
        fs::write(store.directory("one").join(PROMPT), "x").unwrap();
        assert_eq!(store.state("one").unwrap(), State::Interrupted);
    }
}
