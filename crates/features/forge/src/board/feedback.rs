//! 目前分支那個 MR 的失敗檢查與還沒處理的 review 留言，以及要給 agent 看的那段 log。

use std::iter;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Forge, execute, github, gitlab};
use am_core::trf;

/// 一段 log 最多留幾行、幾個位元組
const LINES: usize = 200;
const BYTES: usize = 16 * 1024;

/// 一個失敗的檢查
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Check {
    pub name: String,
    pub url: String,
    /// 拿得到 log 的工作代號；別的服務回報的檢查只有網址，是空的
    pub job: String,
}

/// 一串還沒解決的留言，或 review、MR 下面的一則留言
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Comment {
    pub url: String,
    pub author: String,
    /// 留在哪個檔案；不是留在程式碼上的是空的
    pub path: String,
    pub line: Option<u64>,
    /// 留在被刪掉的行，行號是改之前的
    pub removed: bool,
    /// 整串的內容，回覆接在後面
    pub body: String,
}

impl Comment {
    /// `src/a.rs:12`；不是留在程式碼上的是空的
    #[must_use]
    pub fn place(&self) -> String {
        self.line.map_or_else(|| self.path.clone(), |line| format!("{}:{line}", self.path))
    }
}

/// 拿掉 HTML 註解：機器人用來記狀態，網頁上看不到
fn visible(text: &str) -> String {
    let mut found = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("<!--") {
        found.push_str(before);
        rest = after.split_once("-->").map_or("", |(_, end)| end);
    }
    found.push_str(rest);
    found.trim().to_owned()
}

/// 第一則的作者與接在一起的內容；後面的回覆前面加上是誰說的
pub(super) fn joined(notes: impl IntoIterator<Item = (String, String)>) -> Option<(String, String)> {
    let mut notes = notes.into_iter().map(|(who, text)| (who, visible(&text))).filter(|(_, text)| !text.is_empty());
    let (author, first) = notes.next()?;
    let rest = notes.map(|(who, text)| format!("\n\n{who}: {text}"));
    let whole = iter::once(first).chain(rest).collect();
    Some((author, whole))
}

/// 去掉終端機的顏色代碼
fn plain(line: &str) -> String {
    let mut found = String::new();
    let mut letters = line.chars();
    while let Some(letter) = letters.next() {
        if letter == '\u{1b}' {
            // `ESC [ … 字母`
            if letters.next() == Some('[') {
                letters.by_ref().find(char::is_ascii_alphabetic);
            }
        } else if letter != '\u{feff}' {
            found.push(letter);
        }
    }
    // GitLab 用 \r 蓋掉同一行，留最後畫出來的
    found.rsplit('\r').find(|part| !part.trim().is_empty()).unwrap_or_default().trim_end().to_owned()
}

/// `2026-12-21T04:21:28.0727298Z 內容` → 內容
fn untimed(line: &str) -> &str {
    match line.split_once(' ') {
        Some((time, rest)) if time.len() > 19 && time.ends_with('Z') && time.contains('T') => rest,
        _ => line,
    }
}

/// 出錯前的那一段：到最後一個 `##[error]` 為止（之後是收尾），沒有標記就是結尾
fn excerpt(log: &str, forge: Forge) -> String {
    let lines: Vec<String> = log
        .lines()
        .map(|line| match forge {
            // `工作<tab>步驟<tab>時間 內容`
            Forge::GitHub => untimed(&plain(line.splitn(3, '\t').last().unwrap_or(line))).to_owned(),
            Forge::GitLab => plain(line),
        })
        .collect();
    let end =
        lines.iter().rposition(|line| line.starts_with("##[error]")).map_or(lines.len(), |at| at.saturating_add(1));
    let mut size = 0_usize;
    let mut kept: Vec<&str> = lines
        .iter()
        .take(end)
        .rev()
        .filter(|line| !line.trim().is_empty())
        .take(LINES)
        .take_while(|line| {
            size = size.saturating_add(line.len()).saturating_add(1);
            size <= BYTES
        })
        .map(String::as_str)
        .collect();
    kept.reverse();
    kept.join("\n")
}

/// 這個檢查失敗的那一段 log；要連網，可能要幾秒
///
/// # Errors
///
/// 工具沒安裝、沒登入、log 已經過期或連不上。
pub fn log(directory: &Path, forge: Forge, check: &Check) -> Result<String, String> {
    let command = match forge {
        Forge::GitHub => {
            let mut command = github::tool(directory);
            command.args(["run", "view", "--job", &check.job, "--log-failed"]);
            command
        }
        Forge::GitLab => {
            let mut command = gitlab::tool(directory);
            command.args(["api", &format!("projects/:id/jobs/{}/trace", check.job)]);
            command
        }
    };
    let found = execute(command, None)
        .map_err(|problem| trf!("Could not get the log of {name}: {problem}", name = check.name, problem))?;
    Ok(excerpt(&found, forge))
}

#[cfg(test)]
mod tests {
    use super::{BYTES, excerpt, joined};
    use crate::Forge;

    #[test]
    fn keeps_what_leads_to_the_error_and_drops_the_cleanup() {
        let log = "test\tUNKNOWN STEP\t\u{feff}2026-12-21T04:21:28.0727298Z Current runner\n\
                   test\tRun\t2026-12-21T04:21:29.0727298Z \u{1b}[31mFAILED\u{1b}[0m a\tb\n\
                   test\tRun\t2026-12-21T04:21:29.0727298Z ##[error]Process completed with exit code 1.\n\
                   test\tRun\t2026-12-21T04:21:30.0727298Z Cleaning up orphan processes\n";
        assert_eq!(
            excerpt(log, Forge::GitHub),
            "Current runner\nFAILED a\tb\n##[error]Process completed with exit code 1."
        );
        assert_eq!(excerpt("a\r\u{1b}[0Kb\n\nERROR: Job failed\n", Forge::GitLab), "b\nERROR: Job failed");
        let row = format!("{}\n", "x".repeat(100));
        let cut = excerpt(&row.repeat(1000), Forge::GitLab);
        assert!(cut.len() <= BYTES && cut.lines().count() > 100);
    }

    #[test]
    fn a_thread_starts_with_the_first_note() {
        let notes = [("a", "<!-- x\n-->\n一 "), ("b", "<!-- 沒關"), ("c", "二")]
            .map(|(who, text)| (who.to_owned(), text.to_owned()));
        assert_eq!(joined(notes), Some(("a".to_owned(), "一\n\nc: 二".to_owned())));
        assert_eq!(joined([]), None);
    }
}
