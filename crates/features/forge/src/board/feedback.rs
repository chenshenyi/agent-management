//! 目前分支那個 MR 的失敗檢查與還沒處理的 review 留言，以及要給 agent 看的那段 log。

use std::iter;
use std::path::Path;

use serde::Serialize;

use crate::{Forge, SENDING, github, gitlab, wait};
use am_core::terminal::plain;
use am_core::trf;
pub use am_plugin::thread::{Comment, Note};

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

/// 拿掉 HTML 註解：機器人用來記狀態，網頁上看不到
#[must_use]
pub fn visible(text: &str) -> String {
    let mut found = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("<!--") {
        found.push_str(before);
        rest = after.split_once("-->").map_or("", |(_, end)| end);
    }
    found.push_str(rest);
    found.trim().to_owned()
}

/// 其中一則換了內容；不在這一串裡就不動
pub fn revise(comment: &mut Comment, id: &str, body: &str) {
    let mut notes = comment.notes.clone();
    let Some(note) = notes.iter_mut().find(|one| one.id == id) else {
        return;
    };
    body.clone_into(&mut note.body);
    if let Some(made) = joined(notes) {
        comment.body = made.body;
        comment.notes = made.notes;
    }
}

/// 一串留言：作者是第一則的，內容接在一起，後面的回覆前面加上是誰說的；全是空的就沒有
pub(crate) fn joined(notes: Vec<Note>) -> Option<Comment> {
    let mut said = notes.iter().map(|one| (&one.author, visible(&one.body))).filter(|(_, text)| !text.is_empty());
    let (author, first) = said.next()?;
    let rest = said.map(|(who, text)| format!("\n\n{who}: {text}"));
    let (author, body) = (author.clone(), iter::once(first).chain(rest).collect());
    Some(Comment { author, body, notes, ..Comment::default() })
}

/// `2026-12-21T04:21:28.0727298Z 內容` → 內容
pub(crate) fn untimed(line: &str) -> &str {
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
    let found = wait(command, None, SENDING)
        .map_err(|problem| trf!("Could not get the log of {name}: {problem}", name = check.name, problem))?;
    Ok(excerpt(&found, forge))
}

#[cfg(test)]
mod tests {
    use super::{BYTES, Note, excerpt, joined, revise};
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
        let notes = [("a", "<!-- x\n-->\n一 "), ("b", "<!-- 沒關"), ("c", "二")].map(|(who, text)| Note {
            author: who.to_owned(),
            body: text.to_owned(),
            ..Note::default()
        });
        let found = joined(notes.to_vec()).unwrap();
        assert_eq!((found.author.as_str(), found.body.as_str(), found.notes.len()), ("a", "一\n\nc: 二", 3));
        assert_eq!(found.notes[0].body, "<!-- x\n-->\n一 ", "the original is kept for editing");
        assert_eq!(joined(Vec::new()), None);
        let mut changed = found;
        revise(&mut changed, "", "三");
        assert_eq!(changed.body, "三\n\nc: 二");
    }
}
