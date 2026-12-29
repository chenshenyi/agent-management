//! 排隊中的訊息：agent 還在跑時送的下一段指示，這一輪做完後依序送出。

use std::fs::{self};
use std::ops::Not;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::store::Store;
use am_core::file;
use am_core::locale::tr;
use am_core::lock::Held;
use am_core::problem::{Outcome, Problem};

const QUEUE: &str = "queue.json";
const QUEUE_LOCK: &str = "queue.lock";
/// 有這個檔案代表暫停中
const HELD: &str = "queue.held";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queued {
    pub prompt: String,
    /// 附件的絕對路徑
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<PathBuf>,
    /// 在終端機接手期間送來的：那裡結束就送，不必等使用者放行
    #[serde(default, skip_serializing_if = "Not::not")]
    pub later: bool,
}

impl Queued {
    pub const fn new(prompt: String, attachments: Vec<PathBuf>) -> Self {
        Self { prompt, attachments, later: false }
    }
}

/// 持有期間別的行程不能改佇列，執行中的行程也不能決定「沒有下一個了」
pub fn lock(store: &Store, id: &str) -> Outcome<Held> {
    file::hold(&store.state_directory(id).join(QUEUE_LOCK))
}

/// 排隊中的訊息，先送的在前
pub fn load(store: &Store, id: &str) -> Outcome<Vec<Queued>> {
    Ok(file::read(&store.data_directory(id).join(QUEUE))?.unwrap_or_default())
}

/// 佇列暫停中：在終端機接手過，原本排的不一定還適用，使用者確認之前不送
pub fn held(store: &Store, id: &str) -> bool {
    store.data_directory(id).join(HELD).exists()
}

/// 暫停或放行；要先拿 `lock`。空的佇列沒有東西要暫停
pub fn hold(store: &Store, id: &str, on: bool) -> Outcome {
    let path = store.data_directory(id).join(HELD);
    if on && !load(store, id)?.is_empty() {
        return fs::write(&path, "").map_err(|error| Problem::io(tr("write"), &path, &error));
    }
    file::remove(&path)
}

/// 改佇列前要先拿 `lock`；空的佇列不留檔案，也不再暫停
pub fn save(store: &Store, id: &str, queue: &[Queued]) -> Outcome {
    let path = store.data_directory(id).join(QUEUE);
    if !queue.is_empty() {
        return file::write(&path, &queue);
    }
    file::remove(&path)?;
    hold(store, id, false)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Queued, Store, held, hold, load, lock, save};

    #[test]
    fn queue_keeps_order_and_leaves_no_file_when_empty() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path(), root.path(), root.path());
        fs::create_dir_all(store.data_directory("one")).unwrap();
        let items = ["甲", "乙"].map(|prompt| Queued::new(prompt.to_owned(), Vec::new()));
        let _lock = lock(&store, "one").unwrap();
        save(&store, "one", &items).unwrap();
        assert_eq!(load(&store, "one").unwrap(), items);
        hold(&store, "one", true).unwrap();
        assert!(held(&store, "one"));
        save(&store, "one", &[]).unwrap();
        // 清空就不再暫停；沒有東西時也暫停不了，之後排的才不會卡住
        hold(&store, "one", true).unwrap();
        assert!(!held(&store, "one"));
        assert!(!store.data_directory("one").join("queue.json").exists());
        assert_eq!(load(&store, "one").unwrap(), []);
    }
}
