//! session 旁邊的空檔案記號：看過結果了沒、要不要通知。

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::store::Store;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

/// 修改時間是最後一次看結果的時間
const SEEN: &str = "seen";
/// 不通知、也不算進數字
const QUIET: &str = "quiet";

pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|found| found.modified()).ok()
}

/// 寫一個空檔案；已經有的更新修改時間
pub fn touch(path: &Path) -> Outcome {
    fs::write(path, "").map_err(|error| Problem::io(tr("write"), path, &error))
}

fn quiet_file(store: &Store, id: &str) -> PathBuf {
    store.data_directory(id).join(QUIET)
}

pub fn seen(store: &Store, id: &str) -> Option<SystemTime> {
    modified(&store.state_directory(id).join(SEEN))
}

pub fn mark_seen(store: &Store, id: &str) -> Outcome {
    let directory = store.state_directory(id);
    fs::create_dir_all(&directory).map_err(|error| Problem::io(tr("create"), &directory, &error))?;
    touch(&directory.join(SEEN))
}

pub fn quiet(store: &Store, id: &str) -> bool {
    quiet_file(store, id).exists()
}

pub fn set_quiet(store: &Store, id: &str, on: bool) -> Outcome {
    let path = quiet_file(store, id);
    if on {
        return touch(&path);
    }
    match fs::remove_file(&path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(Problem::io(tr("delete"), &path, &error)),
        _ => Ok(()),
    }
}
