//! 很大的紀錄檔先只讀結尾：最新一問馬上看得到，前面的另外慢慢讀。

use std::fs::File;
use std::io::{BufRead as _, BufReader, Seek as _, SeekFrom};
use std::path::Path;

use super::Log;

/// 先讀結尾這麼多，沒看到使用者說的話就讀四倍
const FIRST: u64 = 1024 * 1024;
/// 最後一問之後做了很多事時，最多往回找這麼多；再找不到就只有回覆
const LIMIT: u64 = 64 * FIRST;

/// `start` 之後第一行的開頭
fn line_after(path: &Path, start: u64) -> Option<u64> {
    let Some(before) = start.checked_sub(1) else {
        return Some(0);
    };
    let mut reader = BufReader::new(File::open(path).ok()?);
    // 從前一個位元組找起：`start` 剛好是一行的開頭時，那一行才不會被丟掉
    reader.seek(SeekFrom::Start(before)).ok()?;
    let skipped = reader.skip_until(b'\n').ok()?;
    before.checked_add(u64::try_from(skipped).ok()?)
}

/// 結尾的幾問，每一問都是完整的，之後照樣用 `refresh` 接著讀。整份都讀到了就跟從頭讀一樣
#[must_use]
pub fn tail(path: &Path) -> Log {
    tail_of(path, FIRST)
}

fn tail_of(path: &Path, first: u64) -> Log {
    let length = path.metadata().map_or(0, |found| found.len());
    let mut size = first;
    loop {
        let start = length.saturating_sub(size);
        let read = line_after(path, start).unwrap_or_default();
        let mut log = Log { path: path.to_path_buf(), read, partial: read > 0, ..Log::default() };
        log.refresh(path);
        let asked = log.turns.iter().position(|one| !one.question.is_empty());
        if let Some(index) = asked.filter(|_| log.partial) {
            // 第一個問題之前的回覆屬於更早的一問，那一問不完整
            drop(log.turns.drain(..index));
        }
        if asked.is_some() || !log.partial || size >= LIMIT {
            return log;
        }
        size = size.saturating_mul(4);
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, OpenOptions};
    use std::io::Write as _;

    use proptest::prelude::*;

    use super::{Log, tail_of};

    fn line(asked: bool, text: &str) -> String {
        let value = if asked {
            serde_json::json!({"type": "user", "message": {"content": text}, "timestamp": "t"})
        } else {
            serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}], "usage": {"input_tokens": text.len()}}})
        };
        format!("{value}\n")
    }

    proptest! {
        /// 從哪裡開始讀都一樣：結尾的幾問跟從頭讀到的最後幾問相同，之後新增的也接得上
        #[test]
        fn the_tail_is_the_end_of_the_whole(
            said in prop::collection::vec((any::<bool>(), "[a-z 你好]{1,20}x"), 1..20),
            first in 1u64..2000,
        ) {
            let folder = tempfile::tempdir().unwrap();
            let file = folder.path().join("a.jsonl");
            let text: String = said.iter().map(|(asked, text)| line(*asked, text)).collect();
            fs::write(&file, text).unwrap();
            let mut tail = tail_of(&file, first);
            let mut handle = OpenOptions::new().append(true).open(&file).unwrap();
            handle.write_all([line(false, "more"), line(true, "next")].concat().as_bytes()).unwrap();
            tail.refresh(&file);
            let mut whole = Log::default();
            whole.refresh(&file);
            prop_assert!(tail.turns().len() >= 2 || !tail.partial());
            prop_assert!(whole.turns().ends_with(tail.turns()));
            prop_assert_eq!(tail.used(), whole.used());
            prop_assert!(!whole.partial());
        }
    }
}
