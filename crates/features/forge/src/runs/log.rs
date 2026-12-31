//! 一個工作的 log：拿掉終端機的控制碼，太大的只留結尾。

use std::path::Path;

use serde::Serialize;

use crate::api::Site;
use crate::board::feedback::untimed;
use crate::{Forge, TIMEOUT};
use am_core::terminal::plain;

/// 最多留幾行、幾個位元組：中間欄一次畫得完的量
const LINES: usize = 4000;
const BYTES: usize = 1024 * 1024;
/// 一行最多幾個字
const WIDTH: usize = 2000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Log {
    pub lines: Vec<String>,
    /// 前面省略了幾行
    pub omitted: usize,
    /// 第一個看得出是錯誤的那一行（從 1 起算）
    pub error: Option<usize>,
}

/// GitLab 開了時間戳記時，時間後面還有輸出來源的代號（`00O`、`01E`），接一個空格；接續上一行的是 `+`，後面沒有空格
fn uncoded(line: &str) -> &str {
    let rest = untimed(line);
    if rest.len() == line.len() {
        return rest;
    }
    match rest.as_bytes() {
        [first, second, b'O' | b'E', b' ' | b'+', ..] if first.is_ascii_digit() && second.is_ascii_digit() => {
            rest.get(4..).unwrap_or_default()
        }
        [first, second, b'O' | b'E'] if first.is_ascii_digit() && second.is_ascii_digit() => "",
        _ => rest,
    }
}

/// 把網站給的原文整理成要看的樣子
#[must_use]
pub fn shown(raw: &str, forge: Forge) -> Log {
    let mut lines: Vec<String> = raw
        .lines()
        .map(|line| match forge {
            Forge::GitHub => untimed(&plain(line)).to_owned(),
            Forge::GitLab => uncoded(&plain(line)).to_owned(),
        })
        // 折疊區段的記號，畫面上看不到
        .filter(|line| forge != Forge::GitLab || !(line.starts_with("section_start:") || line.starts_with("section_end:")))
        .map(|line| match line.char_indices().nth(WIDTH) {
            Some((at, _)) => format!("{}…", line.get(..at).unwrap_or_default()),
            None => line,
        })
        .collect();
    let mut size = 0_usize;
    let kept = lines
        .iter()
        .rev()
        .take(LINES)
        .take_while(|line| {
            size = size.saturating_add(line.len()).saturating_add(1);
            size <= BYTES
        })
        .count();
    let omitted = lines.len().saturating_sub(kept);
    lines.drain(..omitted);
    let mark = |line: &String| match forge {
        Forge::GitHub => line.starts_with("##[error]"),
        Forge::GitLab => line.starts_with("ERROR:"),
    };
    let error = lines.iter().position(mark).map(|at| at.saturating_add(1));
    Log { lines, omitted, error }
}

/// 要連網，可能要幾秒
///
/// # Errors
///
/// 工具沒安裝、沒登入、還沒有 log（GitHub 要等工作跑完）、已經過期或連不上。
pub fn fetch(directory: &Path, forge: Forge, job: u64) -> Result<Log, String> {
    let endpoint = match forge {
        Forge::GitHub => format!("actions/jobs/{job}/logs"),
        Forge::GitLab => format!("jobs/{job}/trace"),
    };
    let found = Site::here(directory, forge).text(&endpoint, TIMEOUT.saturating_mul(4))?;
    Ok(shown(&found, forge))
}

#[cfg(test)]
mod tests {
    use super::{LINES, shown};
    use crate::Forge;

    #[test]
    fn what_a_terminal_would_hide_is_gone_and_the_failure_is_found() {
        let github = "\u{feff}2026-12-21T04:21:28.0727298Z start\n\
                      2026-12-21T04:21:29.0727298Z \u{1b}[31mFAILED\u{1b}[0m\n\
                      2026-12-21T04:21:29.0727298Z ##[error]exit 1\n";
        let found = shown(github, Forge::GitHub);
        assert_eq!(
            (found.lines, found.error),
            (vec!["start".into(), "FAILED".into(), "##[error]exit 1".into()], Some(3))
        );
        let gitlab = "section_start:1:x\r\u{1b}[0K$ make\nsection_end:2:x\r\u{1b}[0K\n\
                      2026-12-21T04:21:28.072729Z 00O ok\n\
                      2026-12-21T04:21:28.072729Z 00O+section_end:3:y\n\
                      2026-12-21T04:21:28.072729Z 01E+more\nERROR: Job failed: exit code 1\n";
        let other = shown(gitlab, Forge::GitLab);
        assert_eq!(other.lines, ["$ make", "ok", "more", "ERROR: Job failed: exit code 1"]);
        assert_eq!((other.error, other.omitted), (Some(4), 0));
    }

    #[test]
    fn only_the_end_of_a_long_log_is_kept() {
        let raw = (0..LINES + 10).map(|line| line.to_string()).collect::<Vec<_>>().join("\n");
        let found = shown(&raw, Forge::GitLab);
        assert_eq!((found.lines.len(), found.omitted, found.lines[0].as_str()), (LINES, 10, "10"));
        let wide = "x".repeat(3000);
        assert_eq!(shown(&wide, Forge::GitLab).lines[0].chars().count(), 2001);
    }
}
