//! Claude Code 存在電腦上的對話紀錄（只讀）：列出某個工作目錄的對話，讓使用者挑一段接續。

use std::cmp::Reverse;
use std::fs::{self, File};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use crate::goal::{CLEAR, GOAL};
use crate::turns::tagged;

/// 每個紀錄檔只讀開頭這麼多位元組來找標題，檔案可以有幾十 MB
const HEAD_BYTES: u64 = 256 * 1024;
/// 找最後一則回覆時只讀結尾這麼多位元組
const TAIL_BYTES: u64 = 192 * 1024;
const PREVIEW_CHARS: usize = 140;
const TITLE_CHARS: usize = 80;

/// 一段對話
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Past {
    pub id: String,
    /// 第一則使用者訊息的第一行
    pub title: String,
    /// 最後一則 AI 回覆的開頭（一行）；讀不到是空的
    pub preview: String,
    pub modified: SystemTime,
}

/// Claude Code 用工作目錄當資料夾名：非英數字元都換成 `-`
#[must_use]
pub fn folder_name(directory: &Path) -> String {
    directory.to_string_lossy().chars().map(|one| if one.is_ascii_alphanumeric() { one } else { '-' }).collect()
}

fn message_text(message: &Value) -> Option<String> {
    let content = message.get("content")?;
    match content {
        Value::String(text) => Some(text.clone()),
        Value::Array(blocks) => blocks.iter().find_map(|block| block.get("text")?.as_str().map(str::to_owned)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => None,
    }
}

/// 設定目標的那一則的條件；對話可以只用目標開頭
fn goal_condition(text: &str) -> Option<&str> {
    (tagged(text, "command-name")? == GOAL).then(|| tagged(text, "command-args"))?.filter(|one| *one != CLEAR)
}

/// 開頭裡第一則使用者打的訊息：`(工作目錄, 標題)`。系統加的（`isMeta`、指令標籤、Caveat）不算，設定目標的用條件當標題
#[must_use]
pub fn summarize(head: &str) -> Option<(String, String)> {
    head.lines().find_map(|line| {
        let entry: Value = serde_json::from_str(line).ok()?;
        if entry.get("type")?.as_str()? != "user" || entry.get("isMeta").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let text = message_text(entry.get("message")?)?;
        let typed = goal_condition(&text).unwrap_or(&text);
        let first = typed.lines().map(str::trim).find(|one| !one.is_empty())?;
        if first.starts_with('<') || first.starts_with("Caveat:") {
            return None;
        }
        let directory = entry.get("cwd")?.as_str()?.to_owned();
        Some((directory, first.chars().take(TITLE_CHARS).collect()))
    })
}

/// 一個檔案的結尾
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tail {
    pub text: String,
    /// 前面還有沒讀的
    pub cut: bool,
}

/// 結尾最多 `limit` 個位元組；從檔案中間開始讀時，第一行可能只有半行，丟掉。
/// 開頭一次移動四分之一個 `limit`，一直變長的檔案重讀時大部分的行才留在原處
#[must_use]
pub fn tail(mut file: File, limit: u64) -> Tail {
    let length = file.metadata().map_or(0, |metadata| metadata.len());
    let step = limit.div_euclid(4).max(1);
    let start = length.saturating_sub(limit).div_ceil(step).saturating_mul(step);
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_ok() {
        drop(file.take(limit).read_to_end(&mut bytes));
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if start == 0 {
        return Tail { text, cut: false };
    }
    // 整段是同一行（沒有換行的輸出）時留著，不然什麼都看不到
    Tail { text: text.split_once('\n').map(|(_, rest)| rest.to_owned()).unwrap_or(text), cut: true }
}

fn read_tail(path: &Path) -> String {
    File::open(path).map_or_default(|file| tail(file, TAIL_BYTES).text)
}

/// 結尾裡最後一則 AI 回覆的文字（text 區塊接起來）；只有工具呼叫沒有文字的回覆不算
#[must_use]
pub fn last_reply(tail: &str) -> Option<String> {
    tail.lines().rev().find_map(|line| {
        let entry: Value = serde_json::from_str(line).ok()?;
        if entry.get("type")?.as_str()? != "assistant" {
            return None;
        }
        let blocks = entry.get("message")?.get("content")?.as_array()?;
        let text: Vec<&str> = blocks
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text")?.as_str())
            .collect();
        let joined = text.join("\n").trim().to_owned();
        (!joined.is_empty()).then_some(joined)
    })
}

/// 一行的預覽：空白壓成一個，超過長度加刪節號
#[must_use]
pub fn one_line(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > PREVIEW_CHARS {
        format!("{}…", flat.chars().take(PREVIEW_CHARS).collect::<String>())
    } else {
        flat
    }
}

/// 某段對話的紀錄檔（`<設定目錄>/projects/<資料夾>/<id>.jsonl`）。給了工作目錄先看它換算出的資料夾；
/// 那裡沒有（資料夾名稱太長被截短、經過連結、在別處接續）才掃全部
pub fn find_file(config_directory: &Path, directory: Option<&Path>, id: &str) -> Option<PathBuf> {
    let name = format!("{id}.jsonl");
    let projects = config_directory.join("projects");
    let expected = directory.map(|directory| projects.join(folder_name(directory)).join(&name));
    if let Some(found) = expected.filter(|file| file.is_file()) {
        return Some(found);
    }
    fs::read_dir(projects)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path().join(&name))
        .find(|candidate| candidate.is_file())
}

/// 某段對話最後一則 AI 回覆的全文
#[must_use]
pub fn last_reply_of(config_directory: &Path, directory: &Path, id: &str) -> Option<String> {
    last_reply(&read_tail(&find_file(config_directory, Some(directory), id)?))
}

fn read_head(path: &Path) -> String {
    let mut bytes = Vec::new();
    if let Ok(file) = File::open(path) {
        drop(file.take(HEAD_BYTES).read_to_end(&mut bytes));
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn same_directory(recorded: &str, directory: &Path) -> bool {
    let recorded = Path::new(recorded);
    recorded == directory || fs::canonicalize(recorded).is_ok_and(|real| real == directory)
}

/// `directory` 的對話紀錄在哪（不管在不在）
fn file_of(config_directory: &Path, directory: &Path, id: &str) -> PathBuf {
    config_directory.join("projects").join(folder_name(directory)).join(format!("{id}.jsonl"))
}

/// 一個紀錄檔的對話；不是 `directory` 的、或裡面沒有使用者的訊息是 `None`
fn past(path: &Path, directory: &Path, id: String, modified: SystemTime) -> Option<Past> {
    let (recorded, title) = summarize(&read_head(path))?;
    same_directory(&recorded, directory).then(|| {
        let preview = last_reply(&read_tail(path)).map_or_default(|text| one_line(&text));
        Past { id, title, preview, modified }
    })
}

/// [`list`] 列得出來的其中一段；只讀那一個檔
#[must_use]
pub fn one(config_directory: &Path, directory: &Path, id: &str) -> Option<Past> {
    let path = file_of(config_directory, directory, id);
    let modified = fs::metadata(&path).ok()?.modified().ok()?;
    past(&path, directory, id.to_owned(), modified)
}

/// [`one`] 找到的那一段紀錄檔的位置
#[must_use]
pub fn record(config_directory: &Path, directory: &Path, id: &str) -> Option<PathBuf> {
    one(config_directory, directory, id).map(|_| file_of(config_directory, directory, id))
}

/// `directory` 的對話，最近改過的在前，最多 `limit` 段。`directory` 要是正規化過的路徑。
/// 資料夾名稱由路徑換算，所以還要核對紀錄裡的工作目錄
pub fn list(config_directory: &Path, directory: &Path, limit: usize) -> Vec<Past> {
    let folder = config_directory.join("projects").join(folder_name(directory));
    let Ok(entries) = fs::read_dir(&folder) else {
        return Vec::new();
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|extension| extension == "jsonl"))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    files.sort_by_key(|(modified, _)| Reverse(*modified));
    let mut found = Vec::new();
    for (modified, path) in files {
        if found.len() >= limit {
            break;
        }
        let Some(id) = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()) else {
            continue;
        };
        found.extend(past(&path, directory, id, modified));
    }
    found
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::thread;
    use std::time::Duration;

    use super::{find_file, folder_name, list, summarize};

    #[test]
    fn folder_name_replaces_everything_but_letters_and_digits() {
        assert_eq!(folder_name(Path::new("/Users/a-b/.x_y/z")), "-Users-a-b--x-y-z");
    }

    #[test]
    fn the_folder_of_the_working_directory_is_looked_at_first() {
        let root = tempfile::tempdir().unwrap();
        let directory = Path::new("/work/demo");
        let projects = root.path().join("projects");
        for folder in ["elsewhere".to_owned(), folder_name(directory)] {
            fs::create_dir_all(projects.join(&folder)).unwrap();
            fs::write(projects.join(folder).join("id.jsonl"), "").unwrap();
        }
        let expected = projects.join(folder_name(directory)).join("id.jsonl");
        assert_eq!(find_file(root.path(), Some(directory), "id"), Some(expected.clone()));
        fs::remove_file(expected).unwrap();
        let other = Some(projects.join("elsewhere").join("id.jsonl"));
        assert_eq!(find_file(root.path(), Some(directory), "id"), other);
        assert_eq!(find_file(root.path(), None, "id"), other);
        assert_eq!(find_file(root.path(), Some(directory), "missing"), None);
    }

    #[test]
    fn title_is_the_first_message_the_user_typed() {
        let head = concat!(
            "{\"type\":\"mode\"}\n",
            "{\"type\":\"user\",\"isMeta\":true,\"cwd\":\"/w\",\"message\":{\"content\":\"meta\"}}\n",
            "{\"type\":\"user\",\"cwd\":\"/w\",\"message\":{\"content\":\"<command-name>/clear</command-name>\"}}\n",
            "{\"type\":\"user\",\"cwd\":\"/w\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"\\n幫我看看\\n第二行\"}]}}\n",
            "{\"type\":\"user\",\"cwd\":\"/w\",\"mess"
        );
        assert_eq!(summarize(head), Some(("/w".to_owned(), "幫我看看".to_owned())));
        assert_eq!(summarize("{\"type\":\"mode\"}\n"), None);
    }

    #[test]
    fn a_conversation_that_starts_with_a_goal_is_titled_by_its_condition() {
        let goal = |condition: &str| {
            format!(
                "{{\"type\":\"user\",\"cwd\":\"/w\",\"message\":{{\"content\":\"<command-name>/goal</command-name><command-args>{condition}</command-args>\"}}}}\n"
            )
        };
        assert_eq!(summarize(&goal("tests pass")), Some(("/w".to_owned(), "tests pass".to_owned())));
        assert_eq!(summarize(&goal("clear")), None);
        assert_eq!(summarize(&goal("")), None);
    }

    #[test]
    fn lists_newest_first_and_checks_the_recorded_directory() {
        let root = tempfile::tempdir().unwrap();
        let directory = Path::new("/work/demo_repo");
        let folder = root.path().join("projects").join(folder_name(directory));
        fs::create_dir_all(&folder).unwrap();
        let line = |cwd: &str, text: &str| {
            format!("{{\"type\":\"user\",\"cwd\":\"{cwd}\",\"message\":{{\"content\":\"{text}\"}}}}\n")
        };
        fs::write(folder.join("old.jsonl"), line("/work/demo_repo", "舊的")).unwrap();
        // 同樣的資料夾名稱、不同的真實路徑：不能混進來
        fs::write(folder.join("other.jsonl"), line("/work/demo.repo", "別的")).unwrap();
        thread::sleep(Duration::from_millis(20));
        fs::write(folder.join("new.jsonl"), line("/work/demo_repo", "新的")).unwrap();
        let titles: Vec<_> = list(root.path(), directory, 10).into_iter().map(|one| (one.id, one.title)).collect();
        assert_eq!(titles, [("new".to_owned(), "新的".to_owned()), ("old".to_owned(), "舊的".to_owned())]);
        assert_eq!(list(root.path(), directory, 1).len(), 1);
    }

    #[test]
    fn last_reply_is_the_final_assistant_text_and_skips_tool_only_turns() {
        let tail = concat!(
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"第一則\"}]}}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"  最後的\\n回覆  \"},{\"type\":\"tool_use\"}]}}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\"}]}}\n",
            "{\"type\":\"user\",\"message\":{\"content\":\"hi\"}}\n",
            "{\"type\":\"assi"
        );
        assert_eq!(super::last_reply(tail).as_deref(), Some("最後的\n回覆"));
        assert_eq!(super::one_line("a \n  b\tc"), "a b c");
        assert_eq!(super::last_reply("{\"type\":\"user\"}\n"), None);
    }
}
