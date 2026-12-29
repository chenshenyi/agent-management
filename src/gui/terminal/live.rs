//! 一個終端機活著的部分：畫面（xterm.js）與 shell，兩邊的位元組在這裡接起來。

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use am_core::problem::Outcome;
use am_terminal::{Shell, Size};
use am_webview::Console;

/// 送給畫面還沒畫好的最多這麼多，剩下的留在 shell 那邊等
const IN_FLIGHT: usize = 1024 * 1024;
const CHUNK: usize = 256 * 1024;

#[derive(Default)]
pub struct Live {
    directory: PathBuf,
    /// 開來跑這支腳本，不是單純的 shell
    script: Option<PathBuf>,
    /// 只有做不出網頁元件時沒有
    pub console: Option<Console>,
    shell: RefCell<Option<Shell>>,
    in_flight: Cell<usize>,
    /// 網頁載入好了，收得到輸出
    ready: Cell<bool>,
    /// 使用者打過字
    touched: Cell<bool>,
    /// 裡面的程式設的標題，還沒寫下來
    pub title: RefCell<Option<String>>,
    /// 結束或打不開的說明
    pub note: RefCell<String>,
    /// 開過 shell；結束後大小再變也不重開
    started: Cell<bool>,
}

/// shell 結束時的樣子
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    pub code: u32,
    /// 沒打過字就失敗：多半是設定有問題，要讓人看到它說了什麼
    pub at_once: bool,
}

impl Live {
    /// 還沒開 shell，等畫面說它多大
    pub fn new(directory: PathBuf, console: Option<Console>) -> Self {
        Self { directory, console, ..Self::default() }
    }

    /// 裡面跑一支腳本，不是單純的 shell
    pub fn scripted(self, script: PathBuf) -> Self {
        Self { script: Some(script), ..self }
    }

    /// 測試用：裡面跑一段 `/bin/sh`，不碰使用者的 shell 與它的歷史紀錄
    #[cfg(test)]
    pub fn running(script: &str) -> Self {
        let mut command = am_terminal::CommandBuilder::new("/bin/sh");
        command.args(["-c", script]);
        let shell = Shell::run(command, Size { columns: 80, rows: 24 }, || {}).unwrap();
        Self { shell: RefCell::new(Some(shell)), started: Cell::new(true), ready: Cell::new(true), ..Self::default() }
    }

    /// 畫面說它多大，也表示它載入好了：第一次就開 shell，之後跟著改
    pub fn resize(&self, size: Size, wake: impl Fn() + Send + 'static) -> Outcome {
        self.ready.set(true);
        if let Some(shell) = self.shell.borrow().as_ref() {
            shell.resize(size);
        }
        if !self.started.replace(true) {
            let shell = match &self.script {
                Some(script) => Shell::script(&self.directory, script, size, wake),
                None => Shell::start(&self.directory, size, wake),
            };
            self.shell.replace(Some(shell?));
        }
        Ok(())
    }

    pub fn write(&self, bytes: Vec<u8>) {
        self.touched.set(true);
        if let Some(shell) = self.shell.borrow().as_ref() {
            shell.write(bytes);
        }
    }

    pub fn drawn(&self, count: usize) {
        self.in_flight.set(self.in_flight.get().saturating_sub(count));
    }

    /// 畫面正在重新載入：送過去還沒畫的不會再有回音；載入好之前不再送
    pub fn lost(&self) {
        self.ready.set(false);
        self.in_flight.set(0);
    }

    /// 把 shell 的輸出交給畫面；結束而且都交出去了就回傳它怎麼結束的，只回傳一次
    pub fn pump(&self) -> Option<Ended> {
        let mut held = self.shell.borrow_mut();
        let shell = held.as_ref()?;
        while self.ready.get() && self.in_flight.get() < IN_FLIGHT {
            let bytes = shell.take(CHUNK);
            if bytes.is_empty() {
                break;
            }
            if let Some(console) = &self.console {
                self.in_flight.set(self.in_flight.get() + bytes.len());
                console.feed(&bytes);
            }
        }
        let code = shell.ended()?;
        drop(held.take());
        Some(Ended { code, at_once: code != 0 && !self.touched.get() })
    }

    /// 有程式在跑，不是停在提示字元
    pub fn busy(&self) -> bool {
        self.shell.borrow().as_ref().is_some_and(Shell::busy)
    }

    /// shell 開過，現在沒了
    pub fn over(&self) -> bool {
        self.started.get() && self.shell.borrow().is_none()
    }
}
