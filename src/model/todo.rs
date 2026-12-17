//! 每個資料夾的待辦清單，存在 `todos.json`（XDG data）。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::system::problem::{Outcome, Problem};

/// 檔案格式版本（docs/formats.md）
pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// 短代號，命令列用它指定
    pub id: String,
    pub text: String,
    pub done: bool,
    /// RFC 3339
    pub created_at: String,
}

/// 資料夾（正規化過的路徑）→ 它的待辦，新的在後面
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Todos {
    pub version: u32,
    pub lists: BTreeMap<PathBuf, Vec<Item>>,
}

impl Todos {
    pub fn of(&self, directory: &Path) -> &[Item] {
        self.lists.get(directory).map_or(&[], Vec::as_slice)
    }

    /// 清單空了就整個拿掉，檔案才不會越積越多
    pub fn items(&mut self, directory: &Path) -> &mut Vec<Item> {
        self.lists.entry(directory.to_path_buf()).or_default()
    }

    pub fn tidy(&mut self) {
        self.lists.retain(|_, items| !items.is_empty());
    }
}

/// 用代號（或它的開頭）找一項；不唯一或找不到都是錯誤
pub fn find<'items>(items: &'items mut [Item], prefix: &str) -> Result<&'items mut Item, String> {
    let mut matching = items.iter_mut().filter(|item| !prefix.is_empty() && item.id.starts_with(prefix));
    match (matching.next(), matching.next()) {
        (Some(item), None) => Ok(item),
        (None, _) => Err(format!("找不到待辦 {prefix}")),
        (Some(_), Some(_)) => Err(format!("{prefix} 對到不只一項，給長一點")),
    }
}

/// `todos.json`
#[derive(Debug, Clone)]
pub struct TodoFile {
    path: PathBuf,
    lock: PathBuf,
}

impl TodoFile {
    pub const fn new(path: PathBuf, lock: PathBuf) -> Self {
        Self { path, lock }
    }

    pub fn load(&self) -> Outcome<Todos> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| Problem::io("解析", &self.path, &error)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Todos::default()),
            Err(error) => Err(Problem::io("讀取", &self.path, &error)),
        }
    }

    /// 讀、改、寫整段持有鎖，視窗與命令列同時改不會互相蓋掉
    pub fn update(&self, change: impl FnOnce(&mut Todos) -> Outcome) -> Outcome {
        let failed = |error| Problem::io("寫入", &self.path, &error);
        for file in [&self.path, &self.lock] {
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).map_err(failed)?;
            }
        }
        let lock = File::options().create(true).truncate(false).write(true).open(&self.lock).map_err(failed)?;
        lock.lock().map_err(failed)?;
        let mut todos = self.load()?;
        change(&mut todos)?;
        todos.tidy();
        todos.version = VERSION;
        let bytes = serde_json::to_vec_pretty(&todos).map_err(|error| Problem::io("序列化", &self.path, &error))?;
        let temporary = self.path.with_extension("partial");
        fs::write(&temporary, bytes).map_err(failed)?;
        fs::rename(&temporary, &self.path).map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Item, TodoFile, find};

    fn item(id: &str) -> Item {
        Item { id: id.to_owned(), text: id.to_owned(), done: false, created_at: String::new() }
    }

    #[test]
    fn ids_match_by_unique_prefix() {
        let mut items = [item("ab12"), item("ab34"), item("cd56")];
        assert_eq!(find(&mut items, "cd").unwrap().id, "cd56");
        assert!(find(&mut items, "ab").unwrap_err().contains("不只一項"));
        assert!(find(&mut items, "zz").unwrap_err().contains("找不到"));
        assert!(find(&mut items, "").is_err());
    }

    #[test]
    fn empty_lists_are_dropped_when_saving() {
        let root = tempfile::tempdir().unwrap();
        let file = TodoFile::new(root.path().join("todos.json"), root.path().join("todos.lock"));
        let directory = Path::new("/work/a");
        file.update(|todos| {
            todos.items(directory).push(item("x1"));
            todos.items(Path::new("/work/empty"));
            Ok(())
        })
        .unwrap();
        assert_eq!(file.load().unwrap().lists.keys().collect::<Vec<_>>(), [&directory.to_path_buf()]);
        file.update(|todos| {
            todos.items(directory).clear();
            Ok(())
        })
        .unwrap();
        assert!(file.load().unwrap().lists.is_empty());
    }
}
