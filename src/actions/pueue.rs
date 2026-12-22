//! 吃 CPU、記憶體的指令交給 pueue 排隊，一次只跑幾個。只用本程式自己的群組；視窗、命令列、agent 與快速指令都呼叫這裡。

use std::collections::BTreeMap;
use std::env;
use std::io::ErrorKind;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use uuid::Uuid;

use super::Context;
use crate::model::pueue::{Board, GROUP, Origin, Phase, Task, label, parse, wrapped};
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// plugin 目錄裡的 id
pub const PLUGIN: &str = "pueue";
/// 做完的留最近幾個，舊的在加新的時清掉（pueue 會連環境變數一起記著）
const KEPT: usize = 30;
const START_STEP: Duration = Duration::from_millis(100);
const START_ATTEMPTS: u32 = 50;
/// 每次問都會開一個 `pueue`，不能太密
const POLL: Duration = Duration::from_secs(1);
const STOP_STEP: Duration = Duration::from_millis(200);
const STOP_ATTEMPTS: u32 = 50;

/// 現在能不能用
#[derive(Debug)]
pub enum Look {
    /// 沒有安裝
    Missing,
    /// 裝了但 `pueued` 沒在跑；加第一個指令時會啟動，附 pueue 說的話
    Asleep(String),
    Ready(Board),
}

/// 沒安裝時給使用者看的說明
pub fn missing_text() -> &'static str {
    tr("pueue is not installed. Install it with: brew install pueue")
}

/// 執行 `pueue`；沒安裝是 `None`
fn call(arguments: &[&str]) -> Outcome<Option<Result<String, String>>> {
    let output = match paths::command("pueue").args(arguments).stdin(Stdio::null()).output() {
        Ok(output) => output,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(Problem::Fatal(trf!("Could not run {program}: {error}", program = "pueue", error))),
    };
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    Ok(Some(if output.status.success() {
        Ok(text(&output.stdout))
    } else {
        Err([text(&output.stderr), text(&output.stdout)].join("\n").trim().to_owned())
    }))
}

fn ask(arguments: &[&str]) -> Outcome<String> {
    call(arguments)?.ok_or_else(|| Problem::Refused(missing_text().to_owned()))?.map_err(Problem::Fatal)
}

pub fn look() -> Outcome<Look> {
    match call(&["status", "--json"])? {
        None => Ok(Look::Missing),
        Some(Err(reason)) => Ok(Look::Asleep(reason)),
        Some(Ok(text)) => parse(&text).map(Look::Ready).map_err(Problem::Fatal),
    }
}

/// 有沒有安裝；每次都重問，裝好之後不必重開
pub fn installed() -> bool {
    matches!(call(&["--version"]), Ok(Some(Ok(_))))
}

/// 沒有安裝就拒絕
pub fn require() -> Outcome {
    if installed() { Ok(()) } else { Err(Problem::Refused(missing_text().to_owned())) }
}

/// 現在的清單，不啟動任何東西
pub fn board() -> Outcome<Board> {
    match look()? {
        Look::Ready(board) => Ok(board),
        Look::Missing => Err(Problem::Refused(missing_text().to_owned())),
        Look::Asleep(reason) => Err(Problem::Refused(trf!("pueue is not running: {reason}", reason))),
    }
}

/// 啟動 `pueued`。自成行程群組：停掉 agent 時整組結束，不能連它一起
fn wake() -> Outcome<Board> {
    let done = paths::command("pueued")
        .arg("--daemonize")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    done.map_err(|error| Problem::Fatal(trf!("Could not run {program}: {error}", program = "pueued", error)))?;
    for _ in 0..START_ATTEMPTS {
        if let Look::Ready(board) = look()? {
            return Ok(board);
        }
        thread::sleep(START_STEP);
    }
    board()
}

/// 準備好可以加指令：沒在跑就啟動，沒有群組就建（一次跑一個）
fn ready() -> Outcome<Board> {
    let board = match look()? {
        Look::Ready(board) => board,
        Look::Missing => return Err(Problem::Refused(missing_text().to_owned())),
        Look::Asleep(_) => wake()?,
    };
    if !board.fresh {
        return Ok(board);
    }
    let made = ask(&["group", "add", GROUP, "--parallel", "1"]);
    // 別人剛好同時建好也算
    let after = self::board()?;
    if after.fresh { made.map(|_| after) } else { Ok(after) }
}

fn numbers<'task>(tasks: impl Iterator<Item = &'task Task>) -> Vec<String> {
    tasks.map(|one| one.number.to_string()).collect()
}

fn remove(numbers: &[String]) -> Outcome {
    if numbers.is_empty() {
        return Ok(());
    }
    let mut arguments = vec!["remove"];
    arguments.extend(numbers.iter().map(String::as_str));
    ask(&arguments).map(drop)
}

/// 已經在佇列裡執行的指令又來排隊：等的那個位置正被自己佔著，永遠輪不到
pub fn nested() -> bool {
    env::var("PUEUE_GROUP").is_ok_and(|group| group == GROUP)
}

/// 排進去，回傳代號。環境變數照目前這個行程的
pub fn add(directory: &Path, command: &str, origin: &Origin) -> Outcome<String> {
    if command.trim().is_empty() {
        return Err(Problem::Refused(tr("There is nothing to run yet").to_owned()));
    }
    if nested() {
        return Err(Problem::Refused(
            tr("This already runs inside the queue; run the command directly instead").to_owned(),
        ));
    }
    let board = ready()?;
    let ended: Vec<&Task> = board.tasks.iter().filter(|one| one.phase.ended()).collect();
    let old = ended.len().saturating_sub(KEPT.saturating_sub(1));
    // 清不掉舊的不影響排新的
    drop(remove(&numbers(ended.into_iter().take(old))));
    let code: String = Uuid::new_v4().simple().to_string().chars().take(8).collect();
    let place = directory.to_string_lossy();
    let (label, command) = (label(&code, origin), wrapped(command));
    ask(&["add", "--group", GROUP, "--label", &label, "--working-directory", &place, "--", &command])?;
    Ok(code)
}

pub fn find(code: &str) -> Outcome<Task> {
    let gone = || Problem::Refused(trf!("No such command in the queue: {code}", code));
    board()?.find(code).cloned().ok_or_else(gone)
}

/// 等它做完，最多等 `limit`；時間到回傳當時的樣子
pub fn wait(code: &str, limit: Duration) -> Outcome<Task> {
    let began = Instant::now();
    loop {
        let found = find(code)?;
        let left = limit.saturating_sub(began.elapsed());
        if found.phase.ended() || left.is_zero() {
            return Ok(found);
        }
        thread::sleep(left.min(POLL));
    }
}

/// 還沒輪到的拿掉，在跑的停下來，等到真的結束；已經結束或不在了就什麼都不做
pub fn stop(code: &str) -> Outcome {
    for _ in 0..STOP_ATTEMPTS {
        let Some(found) = board()?.find(code).cloned() else {
            return Ok(());
        };
        let number = found.number.to_string();
        // 問完到停下來之間可能剛好開始或結束，失敗就重看一次
        drop(match found.phase {
            Phase::Ended { .. } => return Ok(()),
            Phase::Waiting => call(&["remove", &number])?,
            Phase::Running { .. } => call(&["kill", &number])?,
        });
        thread::sleep(STOP_STEP);
    }
    Err(Problem::Fatal(tr("Could not stop the background command").to_owned()))
}

/// 停掉一個 session 時，它排的也不必再跑；pueue 沒在用時什麼都不做
pub fn stop_session(context: &Context, id: &str) -> Outcome {
    if !context.config.enabled(PLUGIN) {
        return Ok(());
    }
    let Ok(Look::Ready(board)) = look() else {
        return Ok(());
    };
    let own = |one: &&Task| !one.phase.ended() && one.origin == Origin::Session(id.to_owned());
    board.tasks.iter().filter(own).try_for_each(|one| stop(&one.code))
}

/// 輸出的最後 `lines` 行
pub fn output(task: &Task, lines: usize) -> Outcome<Vec<String>> {
    #[derive(Deserialize)]
    struct Log {
        output: String,
    }
    if task.phase == Phase::Waiting {
        return Ok(Vec::new());
    }
    let text = ask(&["log", &task.number.to_string(), "--json", "--lines", &lines.to_string()])?;
    let logs: BTreeMap<usize, Log> = serde_json::from_str(&text)
        .map_err(|error| Problem::Fatal(trf!("Could not read the output from pueue: {error}", error)))?;
    Ok(logs.get(&task.number).map_or_default(|log| log.output.lines().map(str::to_owned).collect()))
}

/// 清掉做完的
pub fn clear() -> Outcome {
    remove(&numbers(board()?.tasks.iter().filter(|one| one.phase.ended())))
}

/// 暫停：在跑的做完，不再開始新的
pub fn set_paused(paused: bool) -> Outcome {
    ready()?;
    let arguments: &[&str] = if paused { &["pause", "--group", GROUP, "--wait"] } else { &["start", "--group", GROUP] };
    ask(arguments).map(drop)
}

/// 一次最多跑幾個；設定由 pueue 自己記著
pub fn set_parallel(count: usize) -> Outcome {
    if count == 0 {
        // pueue 的 0 是不限，那就沒有排隊了
        return Err(Problem::Refused(tr("At least one has to run at a time").to_owned()));
    }
    ready()?;
    ask(&["parallel", &count.to_string(), "--group", GROUP]).map(drop)
}

/// 已經在佇列裡時直接執行，回傳結束碼
pub fn run_here(directory: &Path, command: &str) -> Outcome<i32> {
    let failed = |error| Problem::Fatal(trf!("Could not run {program}: {error}", program = "sh", error));
    let status = Command::new("/bin/sh").args(["-c", command]).current_dir(directory).status().map_err(failed)?;
    Ok(status.code().unwrap_or(1))
}
