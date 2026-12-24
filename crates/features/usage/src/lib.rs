//! token 用量：從 Claude Code 存在磁碟上的對話紀錄（只讀）加總每一則回覆的 `message.usage`。

pub mod limits;
pub mod quota;

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{BufRead as _, BufReader, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

use am_core::locale::tr;
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::Serialize;
use serde_json::Value;

/// 專案排行最多列幾個
const PROJECTS: usize = 8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub replies: u64,
}

impl Tokens {
    /// 這次新處理的量：快取讀取另外算，它通常大很多，混在一起看不出做了多少事
    #[must_use]
    pub const fn fresh(self) -> u64 {
        self.input.saturating_add(self.output).saturating_add(self.cache_write)
    }

    const fn add(&mut self, other: Self) {
        self.input = self.input.saturating_add(other.input);
        self.output = self.output.saturating_add(other.output);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
        self.replies = self.replies.saturating_add(other.replies);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Share {
    pub name: String,
    pub tokens: Tokens,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Report {
    /// 最近一次查到的訂閱額度
    pub quota: Option<quota::Quota>,
    pub today: Tokens,
    /// 期間內的總和
    pub total: Tokens,
    /// 新的在前，沒用的日子也列
    pub days: Vec<Share>,
    /// 用得多的在前
    pub models: Vec<Share>,
    pub projects: Vec<Share>,
}

#[derive(Debug)]
struct Reply {
    /// Unix 秒
    at: i64,
    date: Date,
    model: String,
    project: String,
    tokens: Tokens,
}

/// 記住每個檔案讀到哪裡，之後只讀新增的部分
#[derive(Debug, Default)]
pub struct Scanner {
    /// 只留這個時間（Unix 秒）之後的
    start: i64,
    offsets: HashMap<PathBuf, u64>,
    /// 訊息 id → 用量。同一則回覆分好幾行寫、接續的對話會抄一份舊紀錄，用 id 才不會重複算
    replies: HashMap<String, Reply>,
}

impl Scanner {
    /// 讀 `<設定目錄>/projects` 底下的對話紀錄裡 `start`（Unix 秒）之後的新內容；更早的檔案與回覆不讀也不留。
    /// `start` 比上次早就全部重讀。讀不到的檔案略過
    pub fn scan(&mut self, config: &Path, start: i64) {
        if start < self.start {
            *self = Self::default();
        }
        self.start = start;
        self.replies.retain(|_, reply| reply.at >= start);
        let zone = TimeZone::system();
        let mut pending = vec![config.join("projects")];
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
                let path = entry.path();
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    pending.push(path);
                } else if path.extension().is_some_and(|extension| extension == "jsonl") {
                    self.read(path, &zone);
                }
            }
        }
    }

    fn read(&mut self, path: PathBuf, zone: &TimeZone) {
        let Ok(found) = fs::metadata(&path) else {
            return;
        };
        let modified = found.modified().ok().and_then(|time| Timestamp::try_from(time).ok());
        if modified.is_some_and(|time| time.as_second() < self.start) {
            return;
        }
        let length = found.len();
        let mut offset = self.offsets.get(&path).copied().filter(|offset| *offset <= length).unwrap_or_default();
        if offset == length {
            return;
        }
        let Ok(file) = File::open(&path) else {
            return;
        };
        let mut reader = BufReader::new(file);
        if reader.seek(SeekFrom::Start(offset)).is_err() {
            return;
        }
        let mut line = Vec::new();
        while let Ok(count) = reader.read_until(b'\n', &mut line) {
            // 寫到一半的行下次再讀
            if count == 0 || !line.ends_with(b"\n") {
                break;
            }
            offset = offset.saturating_add(u64::try_from(count).unwrap_or_default());
            self.take(&line, zone);
            line.clear();
        }
        self.offsets.insert(path, offset);
    }

    fn take(&mut self, line: &[u8], zone: &TimeZone) {
        // 大部分的行沒有用量，先用字串比對擋掉再解析
        if !line.windows(8).any(|window| window == b"\"usage\":") {
            return;
        }
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if let Some((id, reply)) = parse(&value, zone).filter(|(_, reply)| reply.at >= self.start) {
            self.replies.insert(id, reply);
        }
    }

    /// `start`（Unix 秒）之後的總和；`model` 有給就只算名稱含它的模型
    pub fn since(&self, start: i64, model: Option<&str>) -> Tokens {
        let wanted = model.map(str::to_lowercase);
        let mut total = Tokens::default();
        for reply in self.replies.values().filter(|reply| reply.at >= start) {
            if wanted.as_ref().is_none_or(|name| reply.model.contains(name.as_str())) {
                total.add(reply.tokens);
            }
        }
        total
    }

    /// 最近 `days` 天（含今天）的彙總
    #[must_use]
    pub fn report(&self, today: Date, days: u16) -> Report {
        let mut report = Report::default();
        let mut by_day = BTreeMap::new();
        let mut date = today;
        for _ in 0..days.max(1) {
            by_day.insert(date, Tokens::default());
            let Ok(previous) = date.yesterday() else {
                break;
            };
            date = previous;
        }
        let mut models: BTreeMap<&str, Tokens> = BTreeMap::new();
        let mut projects: BTreeMap<&str, Tokens> = BTreeMap::new();
        for reply in self.replies.values() {
            let Some(day) = by_day.get_mut(&reply.date) else {
                continue;
            };
            day.add(reply.tokens);
            report.total.add(reply.tokens);
            models.entry(&reply.model).or_default().add(reply.tokens);
            projects.entry(&reply.project).or_default().add(reply.tokens);
        }
        report.today = by_day.get(&today).copied().unwrap_or_default();
        report.days = by_day.into_iter().rev().map(|(day, tokens)| Share { name: day.to_string(), tokens }).collect();
        report.models = ranked(models);
        report.projects = ranked(projects);
        report.projects.truncate(PROJECTS);
        report
    }
}

fn ranked(groups: BTreeMap<&str, Tokens>) -> Vec<Share> {
    let mut all: Vec<Share> =
        groups.into_iter().map(|(name, tokens)| Share { name: name.to_owned(), tokens }).collect();
    all.sort_by_key(|one| Reverse(one.tokens.fresh()));
    all
}

fn parse(value: &Value, zone: &TimeZone) -> Option<(String, Reply)> {
    if value.get("type")?.as_str()? != "assistant" {
        return None;
    }
    let message = value.get("message")?;
    let usage = message.get("usage")?;
    let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or_default();
    let tokens = Tokens {
        input: count("input_tokens"),
        output: count("output_tokens"),
        cache_write: count("cache_creation_input_tokens"),
        cache_read: count("cache_read_input_tokens"),
        replies: 1,
    };
    // 本機產生的假回覆（例：API 錯誤）沒有用量
    if tokens.fresh() == 0 && tokens.cache_read == 0 {
        return None;
    }
    let time: Timestamp = value.get("timestamp")?.as_str()?.parse().ok()?;
    let text = |one: Option<&Value>| one.and_then(Value::as_str).unwrap_or_else(|| tr("unknown")).to_owned();
    let reply = Reply {
        at: time.as_second(),
        date: time.to_zoned_datetime(zone.clone()).date(),
        model: text(message.get("model")),
        project: text(value.get("cwd")),
        tokens,
    };
    Some((message.get("id")?.as_str()?.to_owned(), reply))
}

/// 1234 → `1.2K`、5600000 → `5.6M`
#[must_use]
pub fn compact(count: u64) -> String {
    for (size, unit) in [(1_000_000_000_u64, "B"), (1_000_000, "M"), (1_000, "K")] {
        if count >= size {
            let tenths = count.saturating_mul(10).checked_div(size).unwrap_or_default();
            let whole = tenths.checked_div(10).unwrap_or_default();
            let rest = tenths.checked_rem(10).unwrap_or_default();
            return format!("{whole}.{rest}{unit}");
        }
    }
    count.to_string()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write as _;
    use std::time::{Duration, UNIX_EPOCH};

    use jiff::Timestamp;
    use jiff::civil::date;

    use super::{Scanner, compact};

    fn line(id: &str, output: u64) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"2026-03-10T12:00:00Z","cwd":"/w","message":{{"id":"{id}","model":"m","usage":{{"input_tokens":1,"output_tokens":{output}}}}}}}"#
        )
    }

    #[test]
    fn repeated_ids_count_once_and_appends_are_picked_up() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("projects/-w");
        fs::create_dir_all(&directory).unwrap();
        let file = directory.join("a.jsonl");
        // 最後一行還沒寫完
        fs::write(&file, format!("{0}\n{0}\n{1}", line("one", 5), line("two", 7))).unwrap();
        let mut scanner = Scanner::default();
        scanner.scan(root.path(), 0);
        let report = scanner.report(date(2026, 3, 11), 3);
        assert_eq!((report.total.output, report.total.replies, report.days.len()), (5, 1, 3));
        fs::File::options().append(true).open(&file).unwrap().write_all(b"\n").unwrap();
        scanner.scan(root.path(), 0);
        let appended = scanner.report(date(2026, 3, 11), 3);
        assert_eq!((appended.total.output, appended.total.replies, appended.today.replies), (12, 2, 0));
        assert_eq!(appended.projects.first().unwrap().name, "/w");
        assert_eq!((scanner.since(0, None).output, scanner.since(0, Some("x")).output), (12, 0));
    }

    #[test]
    fn older_conversations_are_read_only_when_a_longer_period_is_asked_for() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("projects/-w");
        fs::create_dir_all(&directory).unwrap();
        let at: Timestamp = "2026-03-10T12:00:00Z".parse().unwrap();
        let written = u64::try_from(at.as_second()).unwrap();
        for (name, modified) in [("untouched", written), ("continued", written + 7200)] {
            fs::write(directory.join(format!("{name}.jsonl")), format!("{}\n", line(name, 5))).unwrap();
            let file = fs::File::options().append(true).open(directory.join(format!("{name}.jsonl"))).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(modified)).unwrap();
        }
        let mut scanner = Scanner::default();
        let mut found = |start: i64| {
            scanner.scan(root.path(), start);
            (scanner.offsets.len(), scanner.replies.len())
        };
        assert_eq!(found(at.as_second() + 3600), (1, 0), "只讀後來有改過的, 裡面太早的回覆不留");
        assert_eq!(found(at.as_second()), (2, 2));
        assert_eq!(found(at.as_second() + 1).1, 0, "過期的清掉");
    }

    #[test]
    fn counts_are_shortened() {
        for (count, text) in [(0, "0"), (999, "999"), (1_250, "1.2K"), (5_600_000, "5.6M")] {
            assert_eq!(compact(count), text, "{count}");
        }
    }
}
