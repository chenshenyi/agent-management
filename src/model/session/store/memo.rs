//! 讀過的 session 檔案記在記憶體裡，檔案沒變就不再開、再解析

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::de::DeserializeOwned;

use crate::model::session::{Exit, Session};
use am_core::file;
use am_core::problem::Outcome;

/// 檔案的「版本」：修改時間加大小；每次寫入都是先寫暫存檔再 rename，一定會變
type Stamp = (SystemTime, u64);

#[derive(Debug, Default)]
pub struct Memo {
    pub sessions: HashMap<PathBuf, (Stamp, Session)>,
    pub exits: HashMap<PathBuf, (Stamp, Exit)>,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let found = fs::metadata(path).ok()?;
    Some((found.modified().ok()?, found.len()))
}

/// 檔案沒變就用記著的，變了才讀。檔案不在或讀不懂回傳 `None`（不記）
pub fn remembered<T: DeserializeOwned + Clone>(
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
