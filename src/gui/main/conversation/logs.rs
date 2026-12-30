//! 最近看過的對話留在記憶體，切回來不必重讀。很大的紀錄第一次看時先只讀結尾，整份在背景讀完再換上。

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use am_chat::transcripts;
use am_chat::turns::{Log, tail};

/// 留幾段對話；留的只有問答的文字
const KEPT: usize = 8;
/// 超過這麼大的第一次看先只讀結尾；以下的一次讀完不到幾十毫秒
const LARGE: u64 = 8 * 1024 * 1024;

#[derive(Debug, Default)]
struct Kept {
    session: String,
    /// 紀錄檔的位置：找它要看過每個專案的資料夾，找到就記著
    file: Option<PathBuf>,
    log: Log,
    /// 背景正在讀的整份
    whole: Option<Receiver<Log>>,
}

impl Kept {
    fn refresh(&mut self, config: &Path, large: u64) {
        let known = self.file.take().filter(|file| file.is_file());
        self.file = known.or_else(|| transcripts::find_file(config, None, &self.session));
        let Some(file) = &self.file else {
            return;
        };
        if self.log.is_new() && self.whole.is_none() && file.metadata().is_ok_and(|found| found.len() > large) {
            self.log = tail(file);
            if self.log.partial() {
                let (sender, whole) = mpsc::channel();
                let path = file.clone();
                thread::spawn(move || {
                    let mut log = Log::default();
                    log.refresh(&path);
                    // 收的一端不在了：那段對話已經沒有留著
                    drop(sender.send(log));
                });
                self.whole = Some(whole);
            }
            return;
        }
        match self.whole.as_ref().map(Receiver::try_recv) {
            Some(Ok(log)) => (self.log, self.whole) = (log, None),
            // 讀的那一端沒讀完就結束了：在這裡讀
            Some(Err(TryRecvError::Disconnected)) => (self.log, self.whole) = (Log::default(), None),
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        self.log.refresh(file);
    }
}

#[derive(Debug, Default)]
pub struct Logs {
    /// 最近看的在最後面
    recent: Vec<Kept>,
}

impl Logs {
    /// 換到這段對話並讀新增的部分
    pub fn open(&mut self, config: &Path, session: &str) -> &Log {
        self.open_large(config, session, LARGE)
    }

    fn open_large(&mut self, config: &Path, session: &str, large: u64) -> &Log {
        let known = self.recent.iter().position(|one| one.session == session);
        let mut kept = known
            .map_or_else(|| Kept { session: session.to_owned(), ..Kept::default() }, |index| self.recent.remove(index));
        kept.refresh(config, large);
        if self.recent.len() >= KEPT {
            self.recent.remove(0);
        }
        &self.recent.push_mut(kept).log
    }

    /// 目前這一段
    pub fn current(&self) -> Option<&Log> {
        self.recent.last().map(|one| &one.log)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::thread;
    use std::time::Duration;

    use super::{KEPT, Logs};

    fn said(texts: &[&str]) -> String {
        let line = |text: &&str| {
            serde_json::json!({"type": "user", "message": {"content": text}, "timestamp": "t"}).to_string()
        };
        texts.iter().flat_map(|text| [line(text), "\n".to_owned()]).collect()
    }

    #[test]
    fn a_large_log_shows_its_end_first_and_the_rest_later() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("projects/p");
        fs::create_dir_all(&folder).unwrap();
        // 中間夾著很長的工具輸出，結尾那一段只看得到最後一問
        let filler = format!("{{\"type\":\"x\",\"data\":\"{}\"}}\n", "a".repeat(2 * 1024 * 1024));
        fs::write(folder.join("one.jsonl"), [said(&["first", "second"]), filler, said(&["third"])].concat()).unwrap();
        let mut logs = Logs::default();
        let log = logs.open_large(root.path(), "one", 1024);
        assert_eq!((log.partial(), log.turns().len()), (true, 1));
        assert_eq!(log.turns()[0].question, "third");
        for _ in 0..500 {
            if !logs.open_large(root.path(), "one", 1024).partial() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let whole = logs.current().unwrap();
        assert_eq!((whole.partial(), whole.turns().len()), (false, 3));
        // 看過別的再回來：不必再從結尾開始
        fs::write(folder.join("two.jsonl"), said(&["other"])).unwrap();
        assert_eq!(logs.open_large(root.path(), "two", u64::MAX).turns().len(), 1);
        assert_eq!(logs.open_large(root.path(), "one", 1024).turns().len(), 3);
        for index in 0..KEPT {
            logs.open(root.path(), &index.to_string());
        }
        assert_eq!(logs.recent.len(), KEPT);
        assert!(logs.recent.iter().all(|one| one.session != "one"));
    }
}
