//! 自己寫的 JSON 檔：寫入先寫暫存檔再換上去，讀的一方不會看到寫一半的內容。
//! 視窗與命令列都會改的用 [`update`]：讀、改、寫整段持有鎖。

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read as _, Seek as _, SeekFrom, Write as _};
use std::marker::PhantomData;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::lock::Held;
use super::problem::{Outcome, Problem};
use crate::locale::tr;
use crate::trf;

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

/// 讀別人放的文字檔（clone 來的 repo、市集）；不存在是 `None`。
/// 只讀一般檔案而且不超過 `limit` 位元組的：符號連結可以指到 repo 外面或 `/dev/zero`
///
/// # Errors
///
/// 讀不到、不是一般檔案、太大，或不是 UTF-8。
pub fn read_plain(path: &Path, limit: u64) -> Outcome<Option<String>> {
    let failed = |error: io::Error| Problem::io(tr("read"), path, &error);
    let found = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        found => found.map_err(failed)?,
    };
    if !found.is_file() || found.len() > limit {
        return Err(Problem::Refused(trf!(
            "{name} has to be a regular file of at most {size} KiB",
            name = path.display(),
            size = limit.div_ceil(1024)
        )));
    }
    let mut text = String::new();
    // 看過大小之後又變大的也只讀到這裡
    File::open(path).and_then(|file| file.take(limit).read_to_string(&mut text)).map_err(failed)?;
    Ok(Some(text))
}

/// 同 [`read_plain`]，但可以是連結，只要最後還在 `top` 裡面；中途的資料夾是連結也算進去
///
/// # Errors
///
/// 讀不到、指到 `top` 外面、不是一般檔案、太大，或不是 UTF-8。
pub fn read_inside(top: &Path, path: &Path, limit: u64) -> Outcome<Option<String>> {
    let failed = |error: io::Error| Problem::io(tr("read"), path, &error);
    let real = match fs::canonicalize(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        found => found.map_err(failed)?,
    };
    if !real.starts_with(fs::canonicalize(top).map_err(failed)?) {
        return Err(Problem::Refused(trf!("{path} is outside this folder", path = path.display())));
    }
    read_plain(&real, limit)
}

/// 換上 `bytes`：先寫在旁邊再改名。是符號連結就換它指到的檔案，權限照原本的；上層資料夾不在就建
///
/// # Errors
///
/// 建資料夾、寫入或改名失敗；原本的內容不動，暫存檔也不留下。
pub fn replace(path: &Path, bytes: &[u8]) -> Outcome {
    swap(path, &fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()), bytes)
}

/// 同 [`replace`]，但不跟著符號連結走：用在別人也能放檔案的地方（repo 裡），內容不會寫到別處
///
/// # Errors
///
/// 同 [`replace`]。
pub fn replace_here(path: &Path, bytes: &[u8]) -> Outcome {
    swap(path, path, bytes)
}

fn swap(path: &Path, target: &Path, bytes: &[u8]) -> Outcome {
    let temporary = beside(target);
    let written = (|| -> io::Result<()> {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let before = fs::metadata(target).ok().map(|found| found.permissions());
        let mode = before.as_ref().map_or(0o666, PermissionsExt::mode);
        // 只開新的：同名的連結不能把內容帶到別處；一開始就用原本的權限，中途也不給別人讀
        let mut file = File::options().write(true).create_new(true).mode(mode).open(&temporary)?;
        file.write_all(bytes)?;
        if let Some(permissions) = before {
            file.set_permissions(permissions)?;
        }
        fs::rename(&temporary, target)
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

/// 存成一個 JSON 檔的內容
pub trait Content: Default + DeserializeOwned + Serialize {
    /// 存檔前整理：填格式版本、拿掉空的
    fn settle(&mut self);
}

/// 視窗與命令列都會改的一個檔案與它的鎖
#[derive(Debug, Clone)]
pub struct Stored<T> {
    path: PathBuf,
    lock: PathBuf,
    content: PhantomData<T>,
}

impl<T: Content> Stored<T> {
    #[must_use]
    pub const fn new(path: PathBuf, lock: PathBuf) -> Self {
        Self { path, lock, content: PhantomData }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// # Errors
    ///
    /// 讀不到或解析不了。
    pub fn load(&self) -> Outcome<T> {
        load(&self.path)
    }

    /// 讀、改、寫整段持有鎖，兩邊同時改不會互相蓋掉
    ///
    /// # Errors
    ///
    /// 上鎖、讀寫失敗，或 `change` 回傳錯誤（那時檔案不動）。
    pub fn update(&self, change: impl FnOnce(&mut T) -> Outcome) -> Outcome {
        update(&self.path, &self.lock, |content: &mut T| {
            change(content)?;
            content.settle();
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::thread;

    use super::{load, read, read_inside, read_plain, remove, replace, replace_here, tail, update, write};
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
    fn a_link_in_someone_elses_folder_is_neither_read_nor_written_through() {
        let root = tempfile::tempdir().unwrap();
        let (outside, link) = (root.path().join("secret"), root.path().join("link"));
        fs::write(&outside, "secret").unwrap();
        symlink(&outside, &link).unwrap();
        assert!(read_plain(&link, 100).unwrap_err().to_string().contains("regular file"));
        assert!(read_plain(&outside, 5).is_err());
        assert_eq!(read_plain(&outside, 6).unwrap().as_deref(), Some("secret"));
        assert_eq!(read_plain(&root.path().join("none"), 6).unwrap(), None);
        // 資料夾裡面的連結可以，指到外面的（含中途的資料夾）不行
        let top = root.path().join("top");
        fs::create_dir_all(&top).unwrap();
        symlink(root.path(), top.join("up")).unwrap();
        fs::write(top.join("own"), "own").unwrap();
        symlink("own", top.join("alias")).unwrap();
        assert_eq!(read_inside(&top, &top.join("alias"), 6).unwrap().as_deref(), Some("own"));
        assert_eq!(read_inside(&top, &top.join("none"), 6).unwrap(), None);
        assert!(read_inside(&top, &top.join("up/secret"), 6).unwrap_err().to_string().contains("outside"));
        replace_here(&link, b"new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_file());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "secret");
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
