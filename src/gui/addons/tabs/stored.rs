//! 分頁自己記的選項：存在 state 資料夾的一個檔案，有變才寫（分頁開著時每幾秒就被問一次）。

use std::ops::{Deref, DerefMut};
use std::path::PathBuf;

use am_core::file;
use serde::Serialize;
use serde::de::DeserializeOwned;

pub(super) struct Stored<T> {
    file: PathBuf,
    now: T,
    written: T,
}

impl<T: Clone + Default + PartialEq + Serialize + DeserializeOwned> Stored<T> {
    /// 沒存過或讀不懂時是預設值
    pub(super) fn open(file: PathBuf) -> Self {
        let now: T = file::load(&file).unwrap_or_default();
        Self { file, written: now.clone(), now }
    }

    /// 寫不進去就下次再試；選項這次仍然有效
    pub(super) fn save(&mut self) {
        if self.now != self.written && file::write(&self.file, &self.now).is_ok() {
            self.written = self.now.clone();
        }
    }
}

impl<T> Deref for Stored<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.now
    }
}

impl<T> DerefMut for Stored<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.now
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;

    use super::Stored;

    #[test]
    fn nothing_is_written_until_something_changes() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("state/tab.json");
        let mut stored = Stored::<BTreeSet<String>>::open(file.clone());
        stored.save();
        assert!(!file.exists());
        stored.insert("history".to_owned());
        stored.save();
        fs::remove_file(&file).unwrap();
        stored.save();
        assert!(!file.exists(), "the same content is not written twice");
        stored.insert("staged".to_owned());
        stored.save();
        assert_eq!(Stored::<BTreeSet<String>>::open(file).len(), 2);
    }
}
