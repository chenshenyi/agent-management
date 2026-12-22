//! 勾了「排進 pueue」的背景指令：交給 pueue 執行，照顧它的行程在外面等，輸出一樣寫進這一次的記錄檔。

use std::env;
use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;

use jiff::Timestamp;

use super::background::End;
use crate::actions::pueue;
use crate::model::pueue::{End as Ending, Origin, Phase};
use crate::model::session::claude::quote;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

const STEP: Duration = Duration::from_millis(100);
/// 每隔幾步問一次 pueue（每次都要開一個行程）
const STEPS: u32 = 10;
/// 連續幾次問不到就放棄
const PATIENCE: u32 = 30;

/// 在哪裡跑、輸出與記號放哪裡
pub(super) struct Place<'run> {
    pub id: &'run str,
    pub directory: &'run Path,
    pub log: &'run Path,
    /// 有這個檔就停下來
    pub stop: &'run Path,
    /// 還沒輪到時有這個檔
    pub waiting: &'run Path,
}

fn late(start: Timestamp, limit: Option<u64>) -> bool {
    let seconds = Timestamp::now().as_second().saturating_sub(start.as_second());
    limit.is_some_and(|limit| u64::try_from(seconds).is_ok_and(|seconds| seconds >= limit))
}

/// 排進去，等到做完。`limit` 是最多跑幾秒，從輪到它開始算
pub(super) fn attempt(place: &Place<'_>, command: &str, limit: Option<u64>) -> Outcome<End> {
    let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_owned());
    let log = quote(&place.log.to_string_lossy());
    let line = format!("exec {} -lc {} >>{log} 2>&1", quote(&shell), quote(command));
    let marked = fs::write(place.waiting, "");
    marked.map_err(|error| Problem::io(tr("write"), place.waiting, &error))?;
    let done = pueue::add(place.directory, &line, &Origin::Quick(place.id.to_owned()))
        .and_then(|code| follow(place, &code, limit));
    drop(fs::remove_file(place.waiting));
    done
}

fn follow(place: &Place<'_>, code: &str, limit: Option<u64>) -> Outcome<End> {
    let mut missed = 0;
    loop {
        match pueue::board() {
            Ok(board) => {
                missed = 0;
                let Some(found) = board.find(code) else {
                    // 還沒輪到就被拿掉
                    return Ok(End::Stopped);
                };
                match &found.phase {
                    Phase::Waiting => {}
                    Phase::Running { start } => {
                        drop(fs::remove_file(place.waiting));
                        if late(*start, limit) {
                            pueue::stop(code)?;
                            return Ok(End::TimedOut);
                        }
                    }
                    Phase::Ended { end: Ending::Exit(status), .. } => return Ok(End::Exit(*status)),
                    Phase::Ended { end: Ending::Killed, .. } => return Ok(End::Stopped),
                    ended @ Phase::Ended { .. } => return Err(Problem::Fatal(ended.label())),
                }
            }
            Err(problem) if missed >= PATIENCE => return Err(problem),
            Err(_) => missed += 1,
        }
        for _ in 0..STEPS {
            if place.stop.exists() {
                pueue::stop(code)?;
                return Ok(End::Stopped);
            }
            thread::sleep(STEP);
        }
    }
}
