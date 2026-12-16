//! 從命令列操作開著的視窗：命令寫成檔案放在 state，視窗讀到就執行並刪掉。

use std::fs::{self, File, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::system::problem::{Outcome, Problem};

const QUEUE: &str = "panel";
const LOCK: &str = "window.lock";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Command {
    /// 選取資料夾、repo、worktree（路徑）或 session（id）
    Select {
        target: String,
    },
    /// 展開或收合一個資料夾、repo、worktree
    Toggle {
        target: PathBuf,
    },
    /// 打開設定頁；帶 repo 就停在它的 worktree 位置
    Settings {
        repository: Option<PathBuf>,
    },
    Rescan,
}

#[derive(Debug, Clone)]
pub struct Panel {
    state: PathBuf,
}

impl Panel {
    pub fn new(state: &Path) -> Self {
        Self { state: state.to_path_buf() }
    }

    fn lock_file(&self) -> Outcome<File> {
        let path = self.state.join(LOCK);
        fs::create_dir_all(&self.state).map_err(|error| Problem::io("建立", &self.state, &error))?;
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|error| Problem::io("開啟", &path, &error))
    }

    /// 視窗開著時持有回傳的檔案；並清掉沒開的時候留下的命令。已經有別的視窗時回傳 `None`
    pub fn claim(&self) -> Outcome<Option<File>> {
        let lock = self.lock_file()?;
        match lock.try_lock() {
            Ok(()) => {
                self.take()?;
                Ok(Some(lock))
            }
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(Problem::io("鎖定", &self.state, &error)),
        }
    }

    pub fn send(&self, command: &Command) -> Outcome {
        match self.lock_file()?.try_lock_shared() {
            Ok(()) => return Err(Problem::Refused("視窗沒有開著".to_owned())),
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => return Err(Problem::io("鎖定", &self.state, &error)),
        }
        let queue = self.state.join(QUEUE);
        let failed = |error| Problem::io("寫入", &queue, &error);
        fs::create_dir_all(&queue).map_err(failed)?;
        // 檔名照時間排，先送的先做
        let name = format!("{}-{}", Timestamp::now().as_nanosecond(), Uuid::new_v4().simple());
        let bytes = serde_json::to_vec(command).map_err(|error| Problem::io("序列化", &queue, &error))?;
        let partial = queue.join(format!("{name}.partial"));
        fs::write(&partial, bytes).map_err(failed)?;
        fs::rename(&partial, queue.join(format!("{name}.json"))).map_err(failed)
    }

    /// 取出排隊中的命令
    pub fn take(&self) -> Outcome<Vec<Command>> {
        let queue = self.state.join(QUEUE);
        let entries = match fs::read_dir(&queue) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(Problem::io("讀取", &queue, &error)),
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
            .collect();
        files.sort();
        let mut commands = Vec::new();
        for file in files {
            let bytes = fs::read(&file).map_err(|error| Problem::io("讀取", &file, &error))?;
            fs::remove_file(&file).map_err(|error| Problem::io("刪除", &file, &error))?;
            commands.extend(serde_json::from_slice(&bytes).ok());
        }
        Ok(commands)
    }
}

#[cfg(test)]
mod tests {
    use super::{Command, Panel};

    #[test]
    fn commands_arrive_in_order_only_while_the_window_is_open() {
        let root = tempfile::tempdir().unwrap();
        let panel = Panel::new(root.path());
        assert!(panel.send(&Command::Rescan).unwrap_err().to_string().contains("沒有開著"));
        let window = panel.claim().unwrap();
        let commands = [Command::Rescan, Command::Select { target: "a".to_owned() }];
        for command in &commands {
            panel.send(command).unwrap();
        }
        assert_eq!(panel.take().unwrap(), commands);
        assert_eq!(panel.take().unwrap(), []);
        drop(window);
    }
}
