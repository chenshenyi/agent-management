//! 視窗與命令列都會改的 JSON 檔：讀、改、寫整段持有鎖，寫入先寫暫存檔再換上去。

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::problem::{Outcome, Problem};
use crate::locale::tr;

/// 檔案不存在時是預設值
///
/// # Errors
///
/// 讀不到或解析不了。
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> Outcome<T> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| Problem::io(tr("parse"), path, &error)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(Problem::io(tr("read"), path, &error)),
    }
}

/// # Errors
///
/// 上鎖、讀寫失敗，或 `change` 回傳錯誤（那時檔案不動）。
pub fn update<T: DeserializeOwned + Default + Serialize>(
    path: &Path,
    lock: &Path,
    change: impl FnOnce(&mut T) -> Outcome,
) -> Outcome {
    let failed = |error| Problem::io(tr("write"), path, &error);
    for file in [path, lock] {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).map_err(failed)?;
        }
    }
    let held = File::options().create(true).truncate(false).write(true).open(lock).map_err(failed)?;
    held.lock().map_err(failed)?;
    let mut content = load(path)?;
    change(&mut content)?;
    let bytes = serde_json::to_vec_pretty(&content).map_err(|error| Problem::io(tr("serialize"), path, &error))?;
    let temporary = path.with_extension("partial");
    fs::write(&temporary, bytes).map_err(failed)?;
    fs::rename(&temporary, path).map_err(failed)
}
