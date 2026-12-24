//! 自己寫的 JSON 檔：寫入先寫暫存檔再換上去，讀的一方不會看到寫一半的內容。
//! 視窗與命令列都會改的用 [`update`]：讀、改、寫整段持有鎖。

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::lock::Held;
use super::problem::{Outcome, Problem};
use crate::locale::tr;

/// 同一個行程裡同時寫同一個檔案時，暫存檔也不能撞名
static WRITES: AtomicU32 = AtomicU32::new(0);

/// 檔案不存在時是 `None`
///
/// # Errors
///
/// 讀不到或解析不了。
pub fn read<T: DeserializeOwned>(path: &Path) -> Outcome<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|error| Problem::io(tr("parse"), path, &error)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Problem::io(tr("read"), path, &error)),
    }
}

/// 檔案不存在時是預設值
///
/// # Errors
///
/// 讀不到或解析不了。
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> Outcome<T> {
    read(path).map(Option::unwrap_or_default)
}

/// 換上 `bytes`：先寫在旁邊再改名。是符號連結就換它指到的檔案，權限照原本的；上層資料夾不在就建
///
/// # Errors
///
/// 建資料夾、寫入或改名失敗；原本的內容不動，暫存檔也不留下。
pub fn replace(path: &Path, bytes: &[u8]) -> Outcome {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let temporary = beside(&target);
    let written = (|| -> io::Result<()> {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&temporary, bytes)?;
        if let Ok(found) = fs::metadata(&target) {
            fs::set_permissions(&temporary, found.permissions())?;
        }
        fs::rename(&temporary, &target)
    })();
    written.map_err(|error| {
        drop(fs::remove_file(&temporary));
        Problem::io(tr("write"), path, &error)
    })
}

fn beside(target: &Path) -> PathBuf {
    let number = WRITES.fetch_add(1, Ordering::Relaxed);
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    target.with_file_name(format!(".{name}.{}.{number}.partial", process::id()))
}

/// # Errors
///
/// 序列化或寫入失敗。
pub fn write(path: &Path, value: &impl Serialize) -> Outcome {
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| Problem::io(tr("serialize"), path, &error))?;
    replace(path, &bytes)
}

/// 本來就不在也算刪掉了
///
/// # Errors
///
/// 刪不掉。
pub fn remove(path: &Path) -> Outcome {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(Problem::io(tr("delete"), path, &error)),
        _ => Ok(()),
    }
}

/// 文字檔的最後幾行；最多往回讀 `bytes`，檔案很長也不慢。讀不到時是空的
#[must_use]
pub fn tail(path: &Path, lines: usize, bytes: u64) -> Vec<String> {
    let read = || -> io::Result<Vec<u8>> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        file.seek(SeekFrom::Start(size.saturating_sub(bytes)))?;
        let mut found = Vec::new();
        file.take(bytes).read_to_end(&mut found)?;
        Ok(found)
    };
    let found = read().unwrap_or_default();
    let text = String::from_utf8_lossy(&found);
    let mut last: Vec<String> = text.lines().rev().take(lines).map(str::to_owned).collect();
    last.reverse();
    last
}

/// 等到拿得到 `lock` 這個檔案的鎖；丟掉就放開
///
/// # Errors
///
/// 開不了鎖檔，或作業系統不給鎖。
pub fn hold(lock: &Path) -> Outcome<Held> {
    let held = (|| {
        if let Some(parent) = lock.parent() {
            fs::create_dir_all(parent)?;
        }
        Held::wait(File::options().create(true).truncate(false).write(true).open(lock)?)
    })();
    held.map_err(|error| Problem::io(tr("lock"), lock, &error))
}

/// # Errors
///
/// 上鎖、讀寫失敗，或 `change` 回傳錯誤（那時檔案不動）。
pub fn update<T: DeserializeOwned + Default + Serialize>(
    path: &Path,
    lock: &Path,
    change: impl FnOnce(&mut T) -> Outcome,
) -> Outcome {
    let _held = hold(lock)?;
    let mut content = load(path)?;
    change(&mut content)?;
    write(path, &content)
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::thread;

    use super::{load, read, remove, replace, tail, update, write};
    use crate::problem::Problem;

    #[test]
    fn a_replaced_file_keeps_its_link_and_mode_and_leaves_nothing_behind() {
        let root = tempfile::tempdir().unwrap();
        let (real, link) = (root.path().join("real.json"), root.path().join("link.json"));
        fs::write(&real, "[]").unwrap();
        fs::set_permissions(&real, Permissions::from_mode(0o600)).unwrap();
        symlink(&real, &link).unwrap();
        write(&link, &vec![1, 2]).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(load::<Vec<u32>>(&real).unwrap(), [1, 2]);
        assert_eq!(fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
        // 寫不進去的（目標是資料夾）也不留暫存檔
        fs::create_dir_all(root.path().join("folder")).unwrap();
        assert!(replace(&root.path().join("folder"), b"x").is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 3);
        remove(&real).unwrap();
        remove(&real).unwrap();
        assert_eq!(read::<Vec<u32>>(&real).unwrap(), None);
    }

    #[test]
    fn only_the_end_of_a_long_file_is_read() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("log");
        assert_eq!(tail(&path, 2, 64), Vec::<String>::new());
        fs::write(&path, "one\ntwo\nthree\n").unwrap();
        assert_eq!(tail(&path, 2, 64), ["two", "three"]);
        assert_eq!(tail(&path, 9, 8), ["o", "three"]);
    }

    #[test]
    fn nobody_loses_a_change_and_a_broken_file_is_left_alone() {
        let root = tempfile::tempdir().unwrap();
        let (path, lock) = (root.path().join("new/list.json"), root.path().join("state/list.lock"));
        let writers: Vec<_> = (0..8)
            .map(|number| {
                let (path, lock) = (path.clone(), lock.clone());
                thread::spawn(move || {
                    update(&path, &lock, |list: &mut Vec<u32>| {
                        list.push(number);
                        Ok(())
                    })
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap().unwrap();
        }
        assert_eq!(load::<Vec<u32>>(&path).unwrap().len(), 8);
        let refused = |_: &mut Vec<u32>| Err(Problem::Refused(String::new()));
        assert!(update(&path, &lock, refused).is_err());
        fs::write(&path, "[1, 2").unwrap();
        assert!(update(&path, &lock, |_: &mut Vec<u32>| Ok(())).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "[1, 2");
    }
}
