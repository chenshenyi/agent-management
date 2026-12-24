//! 檔案鎖。鎖跟著開啟的檔案走：別的執行緒正在開子行程時，還沒換成新程式的子行程手上有一份同樣的檔案，
//! 只關掉自己這份不會放開。所以一律明確解鎖，不靠關檔。

use std::fs::{File, TryLockError};
use std::io;
use std::thread;
use std::time::Duration;

/// 別的行程查有沒有人持有時會短暫鎖住檔案，取得鎖要重試
const RETRY: Duration = Duration::from_millis(25);

/// 持有中的獨佔鎖；丟掉就放開
#[derive(Debug)]
pub struct Held(File);

impl Held {
    /// 等到拿得到為止
    ///
    /// # Errors
    ///
    /// 作業系統不給鎖。
    pub fn wait(file: File) -> io::Result<Self> {
        file.lock().map(|()| Self(file))
    }

    /// 試 `attempts` 次；一直有別人持有時是 `None`
    ///
    /// # Errors
    ///
    /// 作業系統不給鎖。
    pub fn acquire(file: File, attempts: u32) -> io::Result<Option<Self>> {
        for attempt in 0..attempts {
            if attempt > 0 {
                thread::sleep(RETRY);
            }
            match file.try_lock() {
                Ok(()) => return Ok(Some(Self(file))),
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(error)) => return Err(error),
            }
        }
        Ok(None)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // 解不開時關檔仍會放開，只是可能晚一點
        drop(self.0.unlock());
    }
}

/// 有沒有人持有獨佔鎖
///
/// # Errors
///
/// 作業系統不給鎖。
pub fn is_held(file: &File) -> io::Result<bool> {
    match file.try_lock_shared() {
        Ok(()) => file.unlock().map(|()| false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::thread;
    use std::time::Duration;

    use super::{Held, is_held};

    /// 複製出來的檔案代表剛開、還沒換成新程式的子行程手上那一份
    #[test]
    fn letting_go_works_while_a_child_process_still_has_the_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("lock");
        let open = || File::options().create(true).truncate(false).write(true).open(&path).unwrap();

        let file = open();
        let inherited = file.try_clone().unwrap();
        let held = Held::acquire(file, 1).unwrap().unwrap();
        assert!(is_held(&open()).unwrap());
        assert!(Held::acquire(open(), 1).unwrap().is_none());
        drop(held);
        assert!(!is_held(&open()).unwrap());
        drop(inherited);

        // 只是查一下也不能留下鎖
        let probe = open();
        assert!(!is_held(&probe).unwrap());
        assert!(Held::acquire(open(), 1).unwrap().is_some());
        drop(probe);
    }

    #[test]
    fn a_short_probe_by_someone_else_is_waited_out() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("lock");
        let open = || File::options().create(true).truncate(false).write(true).open(&path).unwrap();
        let probe = open();
        probe.lock_shared().unwrap();
        let waiting = thread::spawn(move || {
            thread::sleep(Duration::from_millis(40));
            probe.unlock().unwrap();
        });
        assert!(Held::acquire(open(), 40).unwrap().is_some());
        waiting.join().unwrap();
    }
}
