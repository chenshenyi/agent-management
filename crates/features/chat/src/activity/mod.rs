//! 背景執行的輸出（`stream-json`）裡，agent 丟到背景還在跑的指令與 subagent。檔案只會往後加，所以只讀新的部分。

pub mod files;
pub mod trace;

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Command,
    Agent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub kind: Kind,
    pub description: String,
    /// subagent 最近在做什麼；還沒有進度時是空的
    pub doing: String,
    /// 開始時間（Unix 秒）
    pub started: i64,
}

/// 一個輸出檔讀到哪裡與目前還在跑的
#[derive(Debug, Default)]
pub struct Activity {
    /// 每次啟動都換一個檔案
    inode: u64,
    read: u64,
    tasks: Vec<Task>,
    doing: HashMap<String, String>,
}

fn text(value: &Value, name: &str) -> String {
    value.get(name).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn kind(event: &Value) -> Kind {
    if text(event, "task_type") == "local_agent" { Kind::Agent } else { Kind::Command }
}

impl Activity {
    #[must_use]
    pub fn tasks(&self) -> &[Task] {
        &self.tasks
    }

    /// 清單每次有變，Claude Code 都送完整的一份
    fn add(&mut self, line: &str) {
        let (list, progress) = (line.contains("\"background_tasks_changed\""), line.contains("\"task_progress\""));
        if !list && !progress {
            return;
        }
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            return;
        };
        match event.get("subtype").and_then(Value::as_str) {
            Some("background_tasks_changed") => {
                let all = event.get("tasks").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
                self.tasks = all.iter().map(|one| self.task(one)).collect();
            }
            Some("task_progress") => {
                let (id, doing) = (text(&event, "task_id"), text(&event, "description"));
                if let Some(task) = self.tasks.iter_mut().find(|one| one.id == id) {
                    task.doing.clone_from(&doing);
                }
                self.doing.insert(id, doing);
            }
            _ => {}
        }
    }

    fn task(&self, value: &Value) -> Task {
        let id = text(value, "task_id");
        let milliseconds = value.get("start_time").and_then(Value::as_i64).unwrap_or_default();
        Task {
            kind: kind(value),
            description: text(value, "description"),
            doing: self.doing.get(&id).cloned().unwrap_or_default(),
            started: milliseconds.div_euclid(1000),
            id,
        }
    }

    /// 讀新增的部分；換了檔案或檔案變短就從頭來。讀不到時當作沒有
    pub fn refresh(&mut self, path: &Path) {
        let Some((mut file, found)) =
            File::open(path).ok().and_then(|file| file.metadata().ok().map(|one| (file, one)))
        else {
            *self = Self::default();
            return;
        };
        if found.ino() != self.inode || found.len() < self.read {
            *self = Self { inode: found.ino(), ..Self::default() };
        }
        let mut bytes = Vec::new();
        if found.len() == self.read
            || file.seek(SeekFrom::Start(self.read)).is_err()
            || file.take(found.len().saturating_sub(self.read)).read_to_end(&mut bytes).is_err()
        {
            return;
        }
        // 最後一行可能還沒寫完，留到下一次
        let whole = bytes.iter().rposition(|&byte| byte == b'\n').and_then(|end| bytes.get(..=end)).unwrap_or_default();
        for line in String::from_utf8_lossy(whole).lines() {
            self.add(line);
        }
        self.read = self.read.saturating_add(u64::try_from(whole.len()).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write as _;

    use super::{Activity, Kind};

    const STARTED: &str = r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b1","task_type":"local_bash","description":"Run tests","start_time":1798024980562},{"task_id":"a1","task_type":"local_agent","description":"Look around","start_time":1798024981027}]}"#;
    const PROGRESS: &str =
        r#"{"type":"system","subtype":"task_progress","task_id":"a1","description":"Reading main.rs"}"#;
    const LEFT: &str = r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a1","task_type":"local_agent","description":"Look around","start_time":1798024981027}]}"#;

    #[test]
    fn the_list_follows_the_output_and_starts_over_with_a_new_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("run.json");
        let mut activity = Activity::default();
        activity.refresh(&path);
        assert_eq!(activity.tasks(), []);

        let (begun, rest) = LEFT.split_at(20);
        fs::write(&path, format!("{STARTED}\n{PROGRESS}\n{begun}")).unwrap();
        activity.refresh(&path);
        let found: Vec<_> = activity.tasks().iter().map(|one| (one.kind, one.doing.as_str(), one.started)).collect();
        assert_eq!(found, [(Kind::Command, "", 1_798_024_980), (Kind::Agent, "Reading main.rs", 1_798_024_981)]);

        // 寫到一半的那一行補完；沒做完的保留進度
        fs::File::options().append(true).open(&path).unwrap().write_all(format!("{rest}\n").as_bytes()).unwrap();
        activity.refresh(&path);
        assert_eq!(activity.tasks().len(), 1);
        assert_eq!(activity.tasks()[0].doing, "Reading main.rs");

        fs::rename(&path, root.path().join("old")).unwrap();
        fs::write(&path, format!("{}\n", "x".repeat(4096))).unwrap();
        activity.refresh(&path);
        assert_eq!(activity.tasks(), []);
    }
}
