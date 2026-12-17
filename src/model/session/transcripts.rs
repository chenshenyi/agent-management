//! Claude Code 存在電腦上的對話紀錄（只讀）：列出某個工作目錄的對話，讓使用者挑一段接續。

use std::cmp::Reverse;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

/// 每個紀錄檔只讀開頭這麼多位元組來找標題，檔案可以有幾十 MB
const HEAD_BYTES: u64 = 256 * 1024;
const TITLE_CHARS: usize = 80;

/// 一段對話
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Past {
    pub id: String,
    /// 第一則使用者訊息的第一行
    pub title: String,
    pub modified: SystemTime,
}

/// Claude Code 用工作目錄當資料夾名：非英數字元都換成 `-`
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

/// 開頭裡第一則使用者打的訊息：`(工作目錄, 標題)`。系統加的（`isMeta`、指令標籤、Caveat）不算
pub fn summarize(head: &str) -> Option<(String, String)> {
    head.lines().find_map(|line| {
        let entry: Value = serde_json::from_str(line).ok()?;
        if entry.get("type")?.as_str()? != "user" || entry.get("isMeta").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let text = message_text(entry.get("message")?)?;
        let first = text.lines().map(str::trim).find(|one| !one.is_empty())?;
        if first.starts_with('<') || first.starts_with("Caveat:") {
            return None;
        }
        let directory = entry.get("cwd")?.as_str()?.to_owned();
        Some((directory, first.chars().take(TITLE_CHARS).collect()))
    })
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
        if let Some((recorded, title)) = summarize(&read_head(&path))
            && same_directory(&recorded, directory)
        {
            found.push(Past { id, title, modified });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::thread;
    use std::time::Duration;

    use super::{folder_name, list, summarize};

    #[test]
    fn folder_name_replaces_everything_but_letters_and_digits() {
        assert_eq!(folder_name(Path::new("/Users/a-b/.x_y/z")), "-Users-a-b--x-y-z");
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
}
