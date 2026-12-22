//! 在 Claude Code 存在電腦上的對話紀錄（只讀）裡找字：使用者說的話與 agent 的回覆文字，不含工具輸出與思考。

use std::cmp::Reverse;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use crate::transcripts;
use crate::turns::{Turn, parse};

/// 找到的字前面與後面各留幾個字
const BEFORE: usize = 24;
const AFTER: usize = 120;
/// 同一段對話最多列幾處，一段很長的對話才不會佔滿清單
const PER_CHAT: usize = 5;

/// 找到的一處
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub id: String,
    /// 對話的工作目錄
    pub directory: PathBuf,
    /// 對話的第一句
    pub title: String,
    pub modified: SystemTime,
    /// 第幾問（從 0 起），跟畫面上的分頁一樣
    pub turn: usize,
    /// 使用者說的，不是 agent 的回覆
    pub mine: bool,
    pub before: String,
    pub found: String,
    pub after: String,
}

/// 小寫的字與它在原文的位置；小寫的長度可能跟原文不同，所以逐字對照
fn lowered(text: &str) -> (String, Vec<usize>) {
    let mut lower = String::with_capacity(text.len());
    let mut places = Vec::with_capacity(text.len());
    for (at, letter) in text.char_indices() {
        for small in letter.to_lowercase() {
            lower.push(small);
            places.resize(lower.len(), at);
        }
    }
    (lower, places)
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `wanted` 是小寫的；回傳前文、找到的字、後文，各壓成一行
fn cut(text: &str, wanted: &str) -> Option<[String; 3]> {
    let (lower, places) = lowered(text);
    let at = lower.find(wanted)?;
    let start = places.get(at).copied()?;
    let end = places.get(at.saturating_add(wanted.len())).copied().unwrap_or(text.len());
    let (head, found, tail) = (text.get(..start)?, text.get(start..end)?, text.get(end..)?);
    let skipped = head.chars().count().saturating_sub(BEFORE);
    let mut before: String = head.chars().skip(skipped).collect();
    // 只在同一段裡往前看，句子才看得懂
    before = before.rsplit('\n').next().unwrap_or_default().trim_start().to_owned();
    let spaced = |part: &str, edge: &str| if edge.is_empty() { flat(part) } else { format!("{}{edge}", flat(part)) };
    let before = spaced(&before, if before.ends_with(' ') { " " } else { "" });
    let after: String = tail.chars().take(AFTER).collect();
    let after = format!("{}{}", if after.starts_with(char::is_whitespace) { " " } else { "" }, flat(&after));
    Some([before, flat(found), after])
}

/// 一段對話裡找到的，新的在前；一問一答各最多一處
fn in_turns(turns: &[Turn], wanted: &str) -> Vec<(usize, bool, [String; 3])> {
    let mut found = Vec::new();
    for (index, turn) in turns.iter().enumerate().rev() {
        found.extend(cut(&turn.question, wanted).map(|parts| (index, true, parts)));
        found.extend(turn.replies.iter().find_map(|text| cut(text, wanted)).map(|parts| (index, false, parts)));
        if found.len() >= PER_CHAT {
            break;
        }
    }
    found.truncate(PER_CHAT);
    found
}

/// 紀錄檔裡有沒有可能有這些字：大部分的檔案在這裡就排除，不必解析。
/// 引號、反斜線與空白在 JSON 裡寫法不同，有這些字時不排除
fn maybe(raw: &str, wanted: &str) -> bool {
    let same = !wanted.chars().any(|one| matches!(one, '"' | '\\' | '/') || one.is_whitespace() || one.is_control());
    !same || raw.to_lowercase().contains(wanted)
}

/// 每一段對話的紀錄檔，最近改過的在前；子 agent 的在更裡面一層，不算
fn files(config_directory: &Path) -> Vec<(SystemTime, PathBuf)> {
    let folders = fs::read_dir(config_directory.join("projects")).into_iter().flatten().filter_map(Result::ok);
    let mut found: Vec<(SystemTime, PathBuf)> = folders
        .filter_map(|folder| fs::read_dir(folder.path()).ok())
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|extension| extension == "jsonl"))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    found.sort_by_key(|(modified, _)| Reverse(*modified));
    found
}

/// 一段一段找，最近的在前，找到就交給 `each`；`stop` 變成真就不找了。回傳是不是到了 `limit` 而沒找完
pub fn search(
    config_directory: &Path,
    query: &str,
    limit: usize,
    stop: &AtomicBool,
    mut each: impl FnMut(Vec<Hit>),
) -> bool {
    let wanted = query.trim().to_lowercase();
    if wanted.is_empty() {
        return false;
    }
    let mut total = 0_usize;
    for (modified, path) in files(config_directory) {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        if total >= limit {
            return true;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let raw = String::from_utf8_lossy(&bytes);
        if !maybe(&raw, &wanted) {
            continue;
        }
        let places = in_turns(&parse(&raw), &wanted);
        if places.is_empty() {
            continue;
        }
        let id = path.file_stem().map(|stem| stem.to_string_lossy().into_owned());
        let Some((id, (directory, title))) = id.zip(transcripts::summarize(&raw)) else {
            continue;
        };
        let hits = places.into_iter().map(|(turn, mine, [before, found, after])| Hit {
            id: id.clone(),
            directory: PathBuf::from(&directory),
            title: title.clone(),
            modified,
            turn,
            mine,
            before,
            found,
            after,
        });
        let hits: Vec<Hit> = hits.take(limit.saturating_sub(total)).collect();
        total = total.saturating_add(hits.len());
        each(hits);
    }
    false
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::AtomicBool;

    use serde_json::json;

    use super::{cut, search};

    #[test]
    fn a_piece_is_one_line_around_the_match() {
        let found = cut("第一行\n修正  Login 頁的\n按鈕", "login").unwrap();
        assert_eq!(found, ["修正 ", "Login", " 頁的 按鈕"].map(str::to_owned));
        // 小寫後長度不同的字也切在對的地方
        assert_eq!(cut("İİ abc", "abc").unwrap(), ["İİ ", "abc", ""].map(str::to_owned));
        assert_eq!(cut("abc", "x"), None);
    }

    #[test]
    fn only_what_was_said_is_found_with_its_turn() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("projects/-w");
        fs::create_dir_all(folder.join("a/subagents")).unwrap();
        let line = |value: serde_json::Value| format!("{value}\n");
        let user = |text: &str| line(json!({ "type": "user", "cwd": "/w", "message": { "content": text } }));
        let reply = |block: serde_json::Value| line(json!({ "type": "assistant", "message": { "content": [block] } }));
        let text = [
            user("你好"),
            reply(json!({ "type": "text", "text": "嗨" })),
            user("看 \"needle\" 這個字"),
            reply(json!({ "type": "tool_use", "input": "needle" })),
            line(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "content": "needle" }] } })),
            reply(json!({ "type": "text", "text": "找到 NEEDLE 了" })),
        ];
        fs::write(folder.join("a.jsonl"), text.concat()).unwrap();
        fs::write(folder.join("a/subagents/b.jsonl"), user("needle")).unwrap();
        let run = |query: &str, limit: usize| {
            let mut found = Vec::new();
            let more = search(root.path(), query, limit, &AtomicBool::new(false), |hits| found.extend(hits));
            (found, more)
        };
        let (found, more) = run("needle", 10);
        let shown: Vec<_> = found.iter().map(|one| (one.turn, one.mine, one.found.as_str())).collect();
        assert_eq!((shown, more), (vec![(1, true, "needle"), (1, false, "NEEDLE")], false));
        assert_eq!((found[0].title.as_str(), found[0].directory.to_str()), ("你好", Some("/w")));
        assert_eq!(run("看 \"needle\"", 10).0.len(), 1);
        assert_eq!(run("needle", 1).0.len(), 1);
        assert_eq!((run("  ", 10).0.len(), run("沒有", 10).0.len()), (0, 0));
        let mut stopped = 0;
        search(root.path(), "needle", 10, &AtomicBool::new(true), |hits| stopped += hits.len());
        assert_eq!(stopped, 0);
    }
}
