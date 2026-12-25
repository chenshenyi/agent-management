//! 對話紀錄分成一問一答：使用者送出的訊息，和它之後 claude 說的每一段文字（不含工具呼叫與思考）。
//! 紀錄檔只會往後加，所以記住讀到哪裡，之後只讀新的部分。

mod ending;
mod tail;

use std::fs::File;
use std::io::{BufRead as _, BufReader, Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

use am_core::locale::tr;
use am_core::trf;
use serde_json::Value;

pub use ending::{Ending, asked, ending, same};
pub use tail::tail;

use crate::context;
use crate::goal::{self, Goal};

/// 請 Claude Code 壓縮對話的指令，後面可以接要保留什麼
pub const COMPACT: &str = "/compact";
/// 讀檔一次拿多少
const BLOCK: usize = 1024 * 1024;

/// 一次問答
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Turn {
    /// 送出的訊息；紀錄從中間開始時是空的
    pub question: String,
    /// 照順序的回覆文字
    pub replies: Vec<String>,
    /// 送出時間（RFC 3339）
    pub at: String,
}

/// 使用者訊息裡的文字；圖片寫成 `[圖片]`。工具結果不是使用者說的話
fn text_of(content: &Value) -> Option<String> {
    match content {
        Value::String(text) => Some(text.clone()),
        Value::Array(blocks) => {
            let parts: Vec<&str> = blocks
                .iter()
                .filter_map(|block| match block.get("type")?.as_str()? {
                    "text" => block.get("text")?.as_str(),
                    "image" => Some(tr("[image]")),
                    _ => None,
                })
                .collect();
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => None,
    }
}

pub(crate) fn tagged<'text>(text: &'text str, tag: &str) -> Option<&'text str> {
    let (_, rest) = text.split_once(&format!("<{tag}>"))?;
    rest.split_once(&format!("</{tag}>")).map(|(inside, _)| inside.trim())
}

/// 斜線指令在紀錄裡是標籤，寫回 `/名稱 參數`
fn command(text: &str) -> Option<String> {
    let name = tagged(text, "command-name")?;
    let arguments = tagged(text, "command-args").unwrap_or_default();
    Some(format!("{name} {arguments}").trim().to_owned())
}

/// 使用者打的訊息；系統塞進來的不算
fn typed(text: &str) -> Option<String> {
    let text = text.trim();
    if let Some(command) = command(text) {
        // 沒有回覆的指令：查用量（本程式分支對話時也會留下一則）、清掉目標
        let silent = command.split_whitespace().next() == Some("/context")
            || command.strip_prefix(goal::GOAL).is_some_and(|rest| rest.trim() == goal::CLEAR);
        return (!silent).then_some(command);
    }
    let system = text.starts_with('<') || text.starts_with("Caveat:") || text.starts_with("[Request interrupted");
    (!text.is_empty() && !system).then(|| text.to_owned())
}

fn flag(entry: &Value, name: &str) -> bool {
    entry.get(name).and_then(Value::as_bool) == Some(true)
}

/// 不是使用者說的話
fn hidden(entry: &Value) -> bool {
    ["isMeta", "isSidechain", "isCompactSummary", "isVisibleInTranscriptOnly"].iter().any(|name| flag(entry, name))
        || entry.get("promptSource").and_then(Value::as_str) == Some("system")
}

fn question(entry: &Value) -> Option<String> {
    if hidden(entry) {
        return None;
    }
    match entry.get("type")?.as_str()? {
        "user" => typed(&text_of(entry.get("message")?.get("content")?)?),
        // 在終端機裡 agent 還在做事時打的字
        "attachment" => {
            let attached = entry.get("attachment")?;
            let queued = attached.get("type")?.as_str()? == "queued_command"
                && attached.get("commandMode").and_then(Value::as_str) == Some("prompt");
            typed(&text_of(queued.then(|| attached.get("prompt")).flatten()?)?)
        }
        _ => None,
    }
}

fn reply(entry: &Value) -> Option<String> {
    if entry.get("type")?.as_str()? != "assistant" || flag(entry, "isSidechain") {
        return None;
    }
    let blocks = entry.get("message")?.get("content")?.as_array()?;
    let text: Vec<&str> = blocks
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text")?.as_str())
        .collect();
    let text = text.join("\n");
    (!text.trim().is_empty()).then(|| text.trim().to_owned())
}

/// 紀錄的一行；大多數的行是別的東西（工具輸出、請求內容），先擋掉才不必解析
fn entry(line: &str) -> Option<Value> {
    let wanted =
        ["\"type\":\"user\"", "\"type\":\"assistant\"", "\"queued_command\"", "\"compact_boundary\"", goal::STATUS];
    wanted.iter().any(|one| line.contains(one)).then(|| serde_json::from_str(line).ok())?
}

/// 使用者要求壓縮之後的那一句說明；自動壓縮的不算
fn compacted(entry: &Value) -> Option<String> {
    let found =
        entry.get("compactMetadata").filter(|one| one.get("trigger").and_then(Value::as_str) == Some("manual"))?;
    let size = |name: &str| found.get(name).and_then(Value::as_u64).map(|count| count.div_euclid(1000));
    let (before, after) = (size("preTokens")?, size("postTokens")?);
    Some(trf!("Compacted from {before}k to {after}k tokens", before, after))
}

/// 一筆紀錄加進 `turns`
fn add(turns: &mut Vec<Turn>, entry: &Value) {
    let at = entry.get("timestamp").and_then(Value::as_str).unwrap_or_default().to_owned();
    if let Some(question) = question(entry) {
        turns.push(Turn { question, replies: Vec::new(), at });
    } else if let Some(text) = reply(entry) {
        if turns.is_empty() {
            turns.push(Turn { at, ..Turn::default() });
        }
        if let Some(last) = turns.last_mut() {
            last.replies.push(text);
        }
    }
}

/// 整份紀錄的問答
#[must_use]
pub fn parse(text: &str) -> Vec<Turn> {
    let mut turns = Vec::new();
    for found in text.lines().filter_map(entry) {
        add(&mut turns, &found);
    }
    turns
}

/// 一個紀錄檔讀到哪裡與目前的問答
#[derive(Debug, Default)]
pub struct Log {
    path: PathBuf,
    read: u64,
    turns: Vec<Turn>,
    used: Option<u64>,
    /// 壓縮的說明；它在紀錄裡排在 `/compact` 那一問的前面
    compacted: Option<String>,
    goal: Option<Goal>,
    partial: bool,
}

impl Log {
    #[must_use]
    pub fn turns(&self) -> &[Turn] {
        &self.turns
    }

    /// 目前的 context 有多少 token；還沒有回覆過是 `None`
    #[must_use]
    pub const fn used(&self) -> Option<u64> {
        self.used
    }

    /// 還在追的目標，或這一問剛達成的；只有結尾時不知道
    #[must_use]
    pub fn goal(&self) -> Option<&Goal> {
        self.goal.as_ref().filter(|_| !self.partial)
    }

    fn follow(&mut self, found: &Value) {
        goal::follow(&mut self.goal, found, question(found).is_some());
        self.used = context::after(found).or(self.used);
        self.compacted = compacted(found).or_else(|| self.compacted.take());
        add(&mut self.turns, found);
        if let Some(last) =
            self.turns.last_mut().filter(|one| one.question.starts_with(COMPACT) && one.replies.is_empty())
        {
            last.replies.extend(self.compacted.take());
        }
    }

    /// 還沒讀過任何東西
    #[must_use]
    pub const fn is_new(&self) -> bool {
        self.read == 0
    }

    /// 只有結尾：前面還有沒讀的問答，不知道總共幾問
    #[must_use]
    pub const fn partial(&self) -> bool {
        self.partial
    }

    /// 讀新增的部分；換了檔案或檔案變短就從頭來。讀不到時維持原狀
    pub fn refresh(&mut self, path: &Path) {
        let Ok(mut file) = File::open(path) else {
            return;
        };
        let length = file.metadata().map_or(0, |found| found.len());
        if self.path != path || length < self.read {
            *self = Self { path: path.to_path_buf(), ..Self::default() };
        }
        if length == self.read || file.seek(SeekFrom::Start(self.read)).is_err() {
            return;
        }
        // 一行一行讀：檔案可以有幾百 MB（大多是工具的輸出），不整份放進記憶體
        let mut reader = BufReader::with_capacity(BLOCK, file.take(length.saturating_sub(self.read)));
        let mut line = Vec::new();
        // 最後一行可能還沒寫完，留到下一次
        while let Ok(size) = reader.read_until(b'\n', &mut line)
            && line.ends_with(b"\n")
        {
            if let Some(found) = entry(&String::from_utf8_lossy(&line)) {
                self.follow(&found);
            }
            self.read = self.read.saturating_add(u64::try_from(size).unwrap_or_default());
            line.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Log, Turn, add, entry};

    fn line(value: &serde_json::Value) -> String {
        value.to_string()
    }

    fn user(content: &str) -> String {
        line(&serde_json::json!({"type": "user", "message": {"content": content}, "timestamp": "t"}))
    }

    fn assistant(text: &str) -> String {
        line(&serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}}))
    }

    fn questions(turns: &[Turn]) -> Vec<&str> {
        turns.iter().map(|one| one.question.as_str()).collect()
    }

    #[test]
    fn only_what_the_user_typed_starts_a_turn() {
        let mut turns = Vec::new();
        let lines = [
            user("第一問"),
            assistant("我看看"),
            line(&serde_json::json!({"type": "user", "message": {"content": [{"type": "tool_result"}]}})),
            line(&serde_json::json!({"type": "assistant", "message": {"content": [{"type": "tool_use"}]}})),
            assistant("做完了"),
            line(&serde_json::json!({"type": "user", "isMeta": true, "message": {"content": "meta"}})),
            line(&serde_json::json!({"type": "user", "isCompactSummary": true, "message": {"content": "摘要"}})),
            line(&serde_json::json!({"type": "user", "promptSource": "system", "message": {"content": "通知"}})),
            line(
                &serde_json::json!({"type": "assistant", "isSidechain": true, "message": {"content": [{"type": "text", "text": "子代理"}]}}),
            ),
            user("<local-command-stdout>x</local-command-stdout>"),
            user("[Request interrupted by user]"),
            user("<command-name>/review</command-name><command-args>high</command-args>"),
            user("<command-name>/context</command-name><command-args></command-args>"),
            user("<command-name>/goal</command-name><command-args>clear</command-args>"),
            line(
                &serde_json::json!({"type": "user", "message": {"content": [{"type": "image"}, {"type": "text", "text": "看圖"}]}}),
            ),
            line(
                &serde_json::json!({"type": "attachment", "attachment": {"type": "queued_command", "commandMode": "prompt", "prompt": "插話"}}),
            ),
            "不是 JSON \"type\":\"user\"".to_owned(),
        ];
        for one in lines.iter().filter_map(|one| entry(one)) {
            add(&mut turns, &one);
        }
        assert_eq!(questions(&turns), ["第一問", "/review high", "[image]\n看圖", "插話"]);
        assert_eq!(turns[0].replies, ["我看看", "做完了"]);
        assert!(turns[3].replies.is_empty(), "剛送出、還沒回覆的也是一頁");
    }

    #[test]
    fn reads_only_what_was_appended() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.jsonl");
        fs::write(&file, format!("{}\n{{\"type\":\"assi", user("問"))).unwrap();
        let mut log = Log::default();
        log.refresh(&file);
        assert_eq!(questions(log.turns()), ["問"]);
        assert!(log.turns()[0].replies.is_empty(), "沒寫完的那行先不算");
        // 寫完剩下的部分
        fs::write(&file, format!("{}\n{}\n", user("問"), assistant("答"))).unwrap();
        log.refresh(&file);
        assert_eq!(log.turns()[0].replies, ["答"]);
        fs::write(&file, format!("{}\n", user("重來"))).unwrap();
        log.refresh(&file);
        assert_eq!(questions(log.turns()), ["重來"], "檔案變短就從頭讀");
    }

    #[test]
    fn compacting_shows_what_it_saved_and_resets_the_count() {
        let used = |total: u64| {
            line(
                &serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "x"}], "usage": {"input_tokens": total}}}),
            )
        };
        let boundary = |trigger: &str| {
            line(
                &serde_json::json!({"type": "system", "subtype": "compact_boundary", "compactMetadata": {"trigger": trigger, "preTokens": 32_205, "postTokens": 8_332}}),
            )
        };
        let asked = || user("<command-name>/compact</command-name><command-args>keep names</command-args>");
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.jsonl");
        for lines in [[boundary("manual"), asked()], [asked(), boundary("manual")]] {
            fs::write(&file, format!("{}\n{}\n{}\n", user("問"), used(32_205), lines.join("\n"))).unwrap();
            let mut log = Log::default();
            log.refresh(&file);
            assert_eq!(log.turns()[1].question, "/compact keep names");
            assert_eq!(log.turns()[1].replies, ["Compacted from 32k to 8k tokens"]);
            assert_eq!(log.used(), Some(8_332));
        }
        // 自動壓縮只影響用量，不插話
        fs::write(&file, format!("{}\n{}\n{}\n", user("問"), used(32_205), boundary("auto"))).unwrap();
        let mut log = Log::default();
        log.refresh(&file);
        assert_eq!((log.turns()[0].replies.len(), log.used()), (1, Some(8_332)));
    }
}

#[cfg(test)]
mod properties {
    use std::fs::{self, OpenOptions};
    use std::io::Write as _;

    use proptest::prelude::*;

    use super::Log;

    fn transcript(texts: &[String]) -> String {
        let mut all = String::new();
        for (index, text) in texts.iter().enumerate() {
            let kind = if index % 2 == 0 { "user" } else { "assistant" };
            let body = if kind == "user" {
                serde_json::json!({"type": "user", "message": {"content": text}, "timestamp": "t"})
            } else {
                serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}})
            };
            all.push_str(&body.to_string());
            all.push('\n');
        }
        all
    }

    proptest! {
        // 紀錄一直在長：分幾次讀（中間可能停在一行的中間）跟一次讀完要得到一樣的結果
        #[test]
        fn reading_in_pieces_equals_reading_at_once(
            texts in prop::collection::vec("[a-z 你好]{1,20}", 1..8),
            cuts in prop::collection::vec(0usize..2000, 0..5),
        ) {
            let text = transcript(&texts);
            let directory = tempfile::tempdir().unwrap();
            let file = directory.path().join("log.jsonl");
            let mut at_once = Log::default();
            fs::write(&file, &text).unwrap();
            at_once.refresh(&file);

            let mut pieces = Log::default();
            fs::write(&file, "").unwrap();
            let mut points: Vec<usize> = cuts.iter().map(|cut| cut % (text.len() + 1)).collect();
            points.push(text.len());
            points.sort_unstable();
            let mut written = 0;
            for point in points {
                // 切在字元中間的話讀的一端會看到半個字元；紀錄裡只有 ASCII 與完整的字，所以挑字元邊界
                let mut end = point;
                while !text.is_char_boundary(end) {
                    end += 1;
                }
                let mut handle = OpenOptions::new().append(true).open(&file).unwrap();
                handle.write_all(&text.as_bytes()[written..end]).unwrap();
                written = end;
                pieces.refresh(&file);
            }
            prop_assert_eq!(pieces.turns(), at_once.turns());
        }
    }
}
