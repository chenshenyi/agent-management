//! 目前分支的 MR 多久重查：平常照過期時間，剛推送、檢查在跑或剛跑完時不等。

use super::super::{Key, Pushes};
use super::desk::{RUNNING, Shelf};
use am_forge::address::Address;
use am_forge::board;
use am_forge::cache::{FRESH, RETRY};

#[derive(Debug, Default)]
pub(super) struct Watching {
    pushes: Pushes,
    /// 上次看的那個 MR，檢查還在跑
    running: Option<Address>,
}

impl Watching {
    /// 該重查的在背景查：`key` 那個分支的清單，與它的 MR（`address`）
    pub(super) fn look(&mut self, known: &Shelf, key: &Key, address: Option<Address>, again: bool) {
        let (directory, forge, branch) = key.clone();
        let pushed = self.pushes.moved(key);
        let running = address.as_ref().is_some_and(|one| known.running(one));
        // 檢查剛跑完：失敗的那幾項列在清單那一份裡
        let settled = !running && address.is_some() && self.running == address;
        if pushed || settled {
            known.boards.outdated(key);
        }
        if let Some(address) = address.as_ref().filter(|_| pushed) {
            known.details.outdated(address);
        }
        let age = match (self.pushes.recent(key), running) {
            (true, _) => RUNNING,
            (false, true) => RETRY,
            (false, false) => FRESH,
        };
        let top = directory.clone();
        known.boards.refresh_within(key, age, again, move || board::fetch(&top, &branch, forge));
        if let Some(address) = &address {
            let age = if running { RUNNING } else { age };
            known.look_within(&directory, address, age, again);
        }
        self.running = address.filter(|_| running);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::thread;
    use std::time::Duration;

    use super::super::desk::Shelf;
    use super::super::page::tests::example;
    use super::Watching;
    use am_forge::Forge;
    use am_forge::board::Board;
    use am_forge::runs::Status;

    /// 檢查跑完的那一刻清單要重查：不然失敗的那幾項要等到過期才出現
    #[test]
    fn the_list_is_read_again_once_when_the_checks_end() {
        let shelf = Shelf::default();
        let key = (PathBuf::from("/nowhere"), Forge::GitHub, "x".to_owned());
        let mut detail = example();
        let address = detail.address.clone();
        let mut watching = Watching::default();
        let mut asked = |status| {
            detail.checks.iter_mut().for_each(|one| one.status = status);
            shelf.details.put(address.clone(), Ok(detail.clone()));
            shelf.boards.put(key.clone(), Ok(Board::default()));
            watching.look(&shelf, &key, Some(address.clone()), false);
            let loading = shelf.boards.known(&key).0;
            while shelf.boards.known(&key).0 {
                thread::sleep(Duration::from_millis(5));
            }
            loading
        };
        assert!(!asked(Status::Passed), "nothing was running before");
        assert!(!asked(Status::Running));
        assert!(asked(Status::Failed), "the checks just ended");
        assert!(!asked(Status::Failed));
    }
}
