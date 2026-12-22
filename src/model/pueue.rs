//! 讀 `pueue status --json`（v4 的格式）：只取需要的欄位，環境變數可能有密鑰，不留也不印。

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::Deserialize;

use am_core::locale::tr;
use am_core::trf;

/// 本程式專用的群組；使用者自己的群組不看也不動
pub const GROUP: &str = "agent-management";

/// 加在每個指令前面：pueue 給的輸入是一直開著的管線，會讀輸入的指令會卡住
const NO_INPUT: &str = "exec </dev/null\n";

/// 誰排的；寫在 pueue 的標籤裡：`<代號> <種類> <id>`
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Session(String),
    Quick(String),
    Person,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    Exit(i32),
    Killed,
    /// 沒能開始之類的，附原因
    Broken(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    Waiting,
    Running { start: Timestamp },
    Ended { start: Timestamp, finish: Timestamp, end: End },
}

impl Phase {
    /// 給程式讀的名稱，不跟著語系變
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running { .. } => "running",
            Self::Ended { end: End::Exit(0), .. } => "succeeded",
            Self::Ended { end: End::Killed, .. } => "stopped",
            Self::Ended { .. } => "failed",
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Waiting => tr("Waiting its turn").to_owned(),
            Self::Running { .. } => tr("Running").to_owned(),
            Self::Ended { end: End::Exit(0), .. } => tr("Succeeded").to_owned(),
            Self::Ended { end: End::Exit(code), .. } => trf!("Failed (exit code {code})", code),
            Self::Ended { end: End::Killed, .. } => tr("Stopped").to_owned(),
            Self::Ended { end: End::Broken(reason), .. } => trf!("Could not run: {reason}", reason),
        }
    }

    pub const fn ended(&self) -> bool {
        matches!(self, Self::Ended { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// 本程式給的代號。pueue 自己的編號清掉之後會重複使用，不能拿來認
    pub code: String,
    /// pueue 的編號
    pub number: usize,
    pub command: String,
    pub directory: String,
    pub origin: Origin,
    pub phase: Phase,
}

/// 群組現在的樣子
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    /// 群組還沒建立
    pub fresh: bool,
    pub paused: bool,
    /// 同時跑幾個；0 是不限
    pub parallel: usize,
    /// 照加入的順序
    pub tasks: Vec<Task>,
}

impl Board {
    pub fn find(&self, code: &str) -> Option<&Task> {
        self.tasks.iter().find(|one| one.code == code)
    }

    pub fn count(&self, name: &str) -> usize {
        self.tasks.iter().filter(|one| one.phase.name() == name).count()
    }
}

#[derive(Deserialize)]
struct Raw {
    tasks: BTreeMap<usize, RawTask>,
    groups: BTreeMap<String, RawGroup>,
}

#[derive(Deserialize)]
struct RawGroup {
    status: String,
    parallel_tasks: usize,
}

#[derive(Deserialize)]
struct RawTask {
    original_command: String,
    path: String,
    group: String,
    label: Option<String>,
    status: RawStatus,
}

#[derive(Deserialize)]
enum RawStatus {
    Locked {},
    Stashed {},
    Queued {},
    Running { start: Timestamp },
    Paused { start: Timestamp },
    Done { start: Timestamp, end: Timestamp, result: RawResult },
}

#[derive(Deserialize)]
enum RawResult {
    Success,
    Failed(i32),
    FailedToSpawn(String),
    Killed,
    Errored,
    DependencyFailed,
}

impl From<RawStatus> for Phase {
    fn from(status: RawStatus) -> Self {
        match status {
            RawStatus::Locked {} | RawStatus::Stashed {} | RawStatus::Queued {} => Self::Waiting,
            RawStatus::Running { start } | RawStatus::Paused { start } => Self::Running { start },
            RawStatus::Done { start, end: finish, result } => {
                let end = match result {
                    RawResult::Success => End::Exit(0),
                    RawResult::Failed(code) => End::Exit(code),
                    RawResult::Killed => End::Killed,
                    RawResult::FailedToSpawn(reason) => End::Broken(reason),
                    RawResult::Errored | RawResult::DependencyFailed => End::Broken("pueue".to_owned()),
                };
                Self::Ended { start, finish, end }
            }
        }
    }
}

fn task(number: usize, raw: RawTask) -> Task {
    let label = raw.label.unwrap_or_default();
    let mut parts = label.splitn(3, ' ');
    let (code, kind, id) = (parts.next(), parts.next(), parts.next().unwrap_or_default().to_owned());
    let origin = match kind {
        Some("session") => Origin::Session(id),
        Some("quick") => Origin::Quick(id),
        _ => Origin::Person,
    };
    Task {
        // 使用者自己用 pueue 加進這個群組的沒有代號，用編號
        code: code.filter(|one| !one.is_empty()).map_or_else(|| number.to_string(), str::to_owned),
        number,
        command: raw.original_command.strip_prefix(NO_INPUT).unwrap_or(&raw.original_command).to_owned(),
        directory: raw.path,
        origin,
        phase: raw.status.into(),
    }
}

/// 解析 `pueue status --json`
pub fn parse(text: &str) -> Result<Board, String> {
    let raw: Raw = serde_json::from_str(text).map_err(|error| {
        trf!("Could not understand the answer of pueue; version 4 or later is needed ({error})", error)
    })?;
    let group = raw.groups.get(GROUP);
    let tasks = raw.tasks.into_iter().filter(|(_, one)| one.group == GROUP).map(|(number, one)| task(number, one));
    Ok(Board {
        fresh: group.is_none(),
        paused: group.is_some_and(|one| one.status != "Running"),
        parallel: group.map_or(1, |one| one.parallel_tasks),
        tasks: tasks.collect(),
    })
}

/// 寫進 pueue 的標籤
pub fn label(code: &str, origin: &Origin) -> String {
    match origin {
        Origin::Session(id) => format!("{code} session {id}"),
        Origin::Quick(id) => format!("{code} quick {id}"),
        Origin::Person => code.to_owned(),
    }
}

/// 交給 pueue 的指令（它用 `sh -c` 執行）
pub fn wrapped(command: &str) -> String {
    [NO_INPUT, command].concat()
}

#[cfg(test)]
mod tests {
    use super::{Board, End, Origin, Phase, label, parse, wrapped};

    fn status(tasks: &str) -> Result<Board, String> {
        parse(&format!(
            r#"{{"tasks":{{{tasks}}},"groups":{{"default":{{"status":"Running","parallel_tasks":1}},
            "agent-management":{{"status":"Paused","parallel_tasks":2}}}}}}"#
        ))
    }

    fn one(number: usize, group: &str, label: &str, state: &str) -> String {
        let command = serde_json::to_string(&wrapped("cargo test")).unwrap();
        format!(
            r#""{number}":{{"id":{number},"created_at":"2026-12-22T10:00:00.123456789+08:00","original_command":{command},
            "command":{command},"path":"/repo","envs":{{"SECRET":"hunter2"}},"group":"{group}","dependencies":[],
            "priority":0,"label":{label},"status":{state}}}"#
        )
    }

    #[test]
    fn every_status_of_version_4_is_understood() {
        let at = r#""enqueued_at":"2026-12-22T10:00:00.5+08:00","start":"2026-12-22T10:00:01.5+08:00""#;
        let done =
            |result: &str| format!(r#"{{"Done":{{{at},"end":"2026-12-22T10:01:01.5+08:00","result":{result}}}}}"#);
        let cases = [
            (r#"{"Queued":{"enqueued_at":"2026-12-22T10:00:00.5+08:00"}}"#.to_owned(), "waiting"),
            (r#"{"Stashed":{"enqueue_at":null}}"#.to_owned(), "waiting"),
            (r#"{"Locked":{"previous_status":{"Stashed":{"enqueue_at":null}}}}"#.to_owned(), "waiting"),
            (format!(r#"{{"Running":{{{at}}}}}"#), "running"),
            (format!(r#"{{"Paused":{{{at}}}}}"#), "running"),
            (done(r#""Success""#), "succeeded"),
            (done(r#"{"Failed":101}"#), "failed"),
            (done(r#"{"FailedToSpawn":"no sh"}"#), "failed"),
            (done(r#""Killed""#), "stopped"),
            (done(r#""Errored""#), "failed"),
            (done(r#""DependencyFailed""#), "failed"),
        ];
        for (state, expected) in cases {
            let board = status(&one(3, "agent-management", r#""ab12 session s-1""#, &state)).unwrap();
            assert_eq!(board.tasks[0].phase.name(), expected, "{state}");
        }
        let failed = status(&one(3, "agent-management", "null", &done(r#"{"Failed":101}"#))).unwrap();
        assert!(matches!(failed.tasks[0].phase, Phase::Ended { end: End::Exit(101), .. }));
    }

    #[test]
    fn only_our_group_counts_and_secrets_are_dropped() {
        let queued = r#"{"Queued":{"enqueued_at":"2026-12-22T10:00:00.5+08:00"}}"#;
        let tasks = [
            one(0, "default", "null", queued),
            one(1, "agent-management", &format!("{:?}", label("ab12", &Origin::Quick("q1".into()))), queued),
            one(2, "agent-management", "null", queued),
        ];
        let board = status(&tasks.join(",")).unwrap();
        assert_eq!((board.fresh, board.paused, board.parallel), (false, true, 2));
        let found = board.find("ab12").unwrap();
        assert_eq!((found.number, found.command.as_str()), (1, "cargo test"));
        assert_eq!(found.origin, Origin::Quick("q1".to_owned()));
        assert_eq!((board.tasks.len(), board.find("2").unwrap().number), (2, 2), "沒有標籤的用編號");
        assert!(!format!("{board:?}").contains("hunter2"));
    }

    #[test]
    fn an_old_version_is_named_as_the_reason() {
        let error = status(&one(0, "agent-management", "null", r#""Running""#)).unwrap_err();
        assert!(error.contains("version 4"), "{error}");
    }
}
