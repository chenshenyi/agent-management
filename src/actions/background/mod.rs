//! 背景執行一個指令（快速指令、worktree 的準備步驟）：另外起一個本程式的行程照顧它（逾時、重試、記錄、通知），視窗關掉也不受影響。
//! 每次執行一個資料夾：`state/quick/<代號>/<開始時間>/`。

mod queued;

use std::env;
use std::fs::{self, File};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::actions::session::open::signal_group;
use crate::actions::{Context, executable};
use crate::model::background::{Limits, Notify};
use am_core::locale::tr;
use am_core::lock::{self, Held};
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use queued::Place;

const JOB: &str = "job.json";
const LOG: &str = "output.log";
const LOCK: &str = "run.lock";
const RESULT: &str = "result.json";
/// 有這個檔就停下來
const STOP: &str = "stop";
/// 排進 pueue、還沒輪到時有這個檔
const WAITING: &str = "waiting";
/// 看輸出時最多往回讀多少
const TAIL_BYTES: u64 = 64 * 1024;
/// 留最近幾次的記錄
const KEPT: usize = 10;

const STEP: Duration = Duration::from_millis(50);
const START_ATTEMPTS: u32 = 100;
const LOCK_ATTEMPTS: u32 = 40;
/// 要它結束後等多久才強制結束
const PATIENCE: Duration = Duration::from_secs(5);
/// 強制結束之後，照顧它的行程還要一點時間收尾
const STOP_ATTEMPTS: u32 = 200;

/// 排程前的檢查指令最多跑多久（秒）
const CHECK_LIMIT: u64 = 60;

/// 這一次要跑什麼；之後改定義不影響已經開始的
#[derive(Debug, Serialize, Deserialize)]
struct Task {
    name: String,
    command: String,
    directory: PathBuf,
    limits: Limits,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    /// 結束碼；被訊號結束是 128 加訊號
    Exit(i32),
    TimedOut,
    Stopped,
}

impl End {
    pub const fn succeeded(self) -> bool {
        matches!(self, Self::Exit(0))
    }

    pub fn label(self) -> String {
        match self {
            Self::Exit(0) => tr("Succeeded").to_owned(),
            Self::Exit(code) => trf!("Failed (exit code {code})", code),
            Self::TimedOut => tr("Timed out").to_owned(),
            Self::Stopped => tr("Stopped").to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// 在 pueue 裡排隊，還沒輪到
    Waiting,
    Running,
    Ended(End),
    /// 照顧它的行程不見了（例：重新開機）
    Interrupted,
}

impl State {
    /// 還沒結束
    pub const fn active(self) -> bool {
        matches!(self, Self::Waiting | Self::Running)
    }

    /// 給程式讀的名稱，不跟著語系變
    pub const fn name(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Ended(End::Exit(0)) => "succeeded",
            Self::Ended(End::Exit(_)) => "failed",
            Self::Ended(End::TimedOut) => "timed_out",
            Self::Ended(End::Stopped) => "stopped",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Waiting => tr("Waiting its turn").to_owned(),
            Self::Running => tr("Running").to_owned(),
            Self::Ended(end) => end.label(),
            Self::Interrupted => tr("Interrupted").to_owned(),
        }
    }
}

/// 最近一次執行
#[derive(Debug, Clone)]
pub struct Run {
    pub state: State,
    /// 開始時間（Unix 秒）
    pub started: i64,
    /// 在哪個資料夾跑的：上層的指令可以在底下任何一個資料夾執行
    pub directory: PathBuf,
    pub log: PathBuf,
}

fn home(context: &Context, id: &str) -> PathBuf {
    context.local.state().join("quick").join(id)
}

/// 每次執行的資料夾，舊的在前
fn runs(home: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(home).into_iter().flatten().flatten().map(|entry| entry.path());
    let mut found: Vec<PathBuf> = entries.filter(|path| path.join(JOB).exists()).collect();
    found.sort();
    found
}

fn running(run: &Path) -> bool {
    File::open(run.join(LOCK)).is_ok_and(|file| lock::is_held(&file).unwrap_or(true))
}

fn state(run: &Path) -> State {
    // 先看鎖再看結果：反過來的話，剛好在中間結束會被當成中斷
    if running(run) {
        return if run.join(WAITING).exists() { State::Waiting } else { State::Running };
    }
    let result = fs::read(run.join(RESULT)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
    result.map_or(State::Interrupted, State::Ended)
}

/// 最近一次。給了 `here` 就只看在那裡跑的，免得別的資料夾的結果被當成這裡的；
/// 還在跑的不管在哪裡都算，那時不能刪也停得掉
pub fn latest(context: &Context, id: &str, here: Option<&Path>) -> Option<Run> {
    let place = |run: &Path| {
        let bytes = fs::read(run.join(JOB)).ok()?;
        serde_json::from_slice::<Task>(&bytes).ok().map(|task| task.directory)
    };
    let mut all: Vec<PathBuf> = runs(&home(context, id));
    all.reverse();
    let active = all.iter().find(|run| running(run));
    let run = active.or_else(|| all.iter().find(|run| here.is_none_or(|here| place(run).as_deref() == Some(here))))?;
    let nanoseconds: i128 = run.file_name()?.to_str()?.parse().ok()?;
    let started = Timestamp::from_nanosecond(nanoseconds).ok()?.as_second();
    Some(Run { state: state(run), started, directory: place(run)?, log: run.join(LOG) })
}

/// 輸出的最後幾行；只讀檔尾，輸出很長也不慢
pub fn tail(log: &Path, lines: usize) -> Vec<String> {
    let read = || -> io::Result<String> {
        let mut file = File::open(log)?;
        let size = file.metadata()?.len();
        file.seek(SeekFrom::Start(size.saturating_sub(TAIL_BYTES)))?;
        let mut bytes = Vec::new();
        file.take(TAIL_BYTES).read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    let text = read().unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all.iter().skip(all.len().saturating_sub(lines)).map(|&line| line.to_owned()).collect()
}

/// 有沒有任何一次還在跑
pub fn any_running(context: &Context, id: &str) -> bool {
    runs(&home(context, id)).iter().any(|run| running(run))
}

fn save(path: &Path, value: &impl Serialize) -> Outcome {
    let bytes = serde_json::to_vec(value).map_err(|error| Problem::io(tr("serialize"), path, &error))?;
    fs::write(path, bytes).map_err(|error| Problem::io(tr("write"), path, &error))
}

fn open_lock(path: &Path) -> Outcome<File> {
    let opened = File::options().create(true).truncate(false).write(true).open(path);
    opened.map_err(|error| Problem::io(tr("open"), path, &error))
}

/// 開始執行，不等它做完
pub(in crate::actions) fn start(
    context: &Context,
    id: &str,
    name: &str,
    directory: &Path,
    command: &str,
    limits: &Limits,
) -> Outcome {
    let home = home(context, id);
    fs::create_dir_all(&home).map_err(|error| Problem::io(tr("create"), &home, &error))?;
    // 視窗、排程與命令列同時按下去時，一個一個來
    let failed = |error| Problem::io(tr("lock"), &home, &error);
    let starting = Held::acquire(open_lock(&home.join("start.lock"))?, LOCK_ATTEMPTS).map_err(failed)?;
    if starting.is_none() || (!limits.parallel && any_running(context, id)) {
        return Err(Problem::Refused(trf!("The previous run of “{name}” has not finished", name)));
    }
    let past = runs(&home);
    for old in past.iter().take(past.len().saturating_sub(KEPT.saturating_sub(1))).filter(|run| !running(run)) {
        drop(fs::remove_dir_all(old));
    }
    let moment = Timestamp::now().as_nanosecond().to_string();
    let run = home.join(&moment);
    fs::create_dir_all(&run).map_err(|error| Problem::io(tr("create"), &run, &error))?;
    let task = Task {
        name: name.to_owned(),
        command: command.to_owned(),
        directory: directory.to_path_buf(),
        limits: limits.clone(),
    };
    save(&run.join(JOB), &task)?;
    let program = executable()?;
    let mut keeper = paths::command(&program)
        .args(["quick", "keep", id, &moment])
        // 自成行程群組：關掉視窗或終端機不影響它
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| Problem::io(tr("start"), &program, &error))?;
    let reaper = thread::spawn(move || keeper.wait());
    for _ in 0..START_ATTEMPTS {
        if running(&run) || run.join(RESULT).exists() {
            return Ok(());
        }
        if reaper.is_finished() {
            break;
        }
        thread::sleep(STEP);
    }
    // 剛好在兩次檢查之間做完也算開始過
    if run.join(RESULT).exists() {
        Ok(())
    } else {
        Err(Problem::Fatal(tr("The background run did not start").to_owned()))
    }
}

/// 停掉正在跑的（全部），等到真的結束；沒在跑時什麼都不做
pub fn stop(context: &Context, id: &str) -> Outcome {
    let active: Vec<PathBuf> = runs(&home(context, id)).into_iter().filter(|run| running(run)).collect();
    for run in &active {
        let marker = run.join(STOP);
        fs::write(&marker, "").map_err(|error| Problem::io(tr("write"), &marker, &error))?;
    }
    for _ in 0..STOP_ATTEMPTS {
        if !active.iter().any(|run| running(run)) {
            return Ok(());
        }
        thread::sleep(STEP);
    }
    Err(Problem::Fatal(tr("Could not stop the background command").to_owned()))
}

/// 刪掉執行記錄
pub(in crate::actions) fn forget(context: &Context, id: &str) -> Outcome {
    let home = home(context, id);
    if !home.exists() {
        return Ok(());
    }
    fs::remove_dir_all(&home).map_err(|error| Problem::io(tr("delete"), &home, &error))
}

/// 先請整個群組結束，不聽再強制。`child` 要一邊收，否則群組一直都在
fn end(child: &mut Child) -> Outcome {
    let group = format!("-{}", child.id());
    for signal in ["TERM", "KILL"] {
        signal_group(signal, &group)?;
        let began = Instant::now();
        while began.elapsed() < PATIENCE {
            let gone = child.try_wait().is_ok_and(|status| status.is_some());
            if gone && !signal_group("0", &group)? {
                return Ok(());
            }
            thread::sleep(STEP);
        }
    }
    Err(Problem::Fatal(tr("Could not stop the background command").to_owned()))
}

/// `stop` 是有了就停下來的檔案
fn attempt(task: &Task, log: &File, stop: Option<&Path>) -> Outcome<End> {
    let copy = || log.try_clone().map_err(|error| Problem::Fatal(trf!("Could not write the log: {error}", error)));
    let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_owned());
    let failed = |error| Problem::Fatal(trf!("Could not run {shell}: {error}", shell, error));
    let mut child = paths::command(&shell)
        // 使用者自己寫的指令，照他的 shell 解讀
        .args(["-lc", &task.command])
        .current_dir(&task.directory)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(copy()?)
        .stderr(copy()?)
        .spawn()
        .map_err(failed)?;
    let began = Instant::now();
    let limit = task.limits.timeout_seconds.map(Duration::from_secs);
    loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            let code = status.code().unwrap_or_else(|| 128_i32.saturating_add(status.signal().unwrap_or_default()));
            return Ok(End::Exit(code));
        }
        let wanted = if stop.is_some_and(Path::exists) {
            Some(End::Stopped)
        } else {
            limit.filter(|limit| began.elapsed() >= *limit).map(|_| End::TimedOut)
        };
        if let Some(reason) = wanted {
            end(&mut child)?;
            return Ok(reason);
        }
        thread::sleep(STEP);
    }
}

/// 跑排程前的檢查指令，等它做完；輸出不留
pub(super) fn check(directory: &Path, command: &str) -> Outcome<End> {
    let nowhere = Path::new("/dev/null");
    let log = File::options().write(true).open(nowhere).map_err(|error| Problem::io(tr("open"), nowhere, &error))?;
    let task = Task {
        name: String::new(),
        command: command.to_owned(),
        directory: directory.to_path_buf(),
        limits: Limits { timeout_seconds: Some(CHECK_LIMIT), ..Limits::default() },
    };
    // 沒有人能中途停它，時間到就結束
    attempt(&task, &log, None)
}

/// 跳系統通知；跳不出來不影響結果
fn notify(task: &Task, end: End) {
    let wanted = match task.limits.notify {
        Notify::Never => false,
        Notify::Failure => !end.succeeded() && end != End::Stopped,
    };
    if !wanted {
        return;
    }
    let script = "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv)\nend run";
    let mut command = paths::command("osascript");
    command.args(["-e", script, &task.name, &end.label()]).stdin(Stdio::null());
    drop(command.stdout(Stdio::null()).stderr(Stdio::null()).status());
}

/// `quick keep` 子命令：跑到結束，記下結果
pub fn keep(context: &Context, id: &str, moment: &str) -> Outcome {
    let run = home(context, id).join(moment);
    let job = run.join(JOB);
    let bytes = fs::read(&job).map_err(|error| Problem::io(tr("read"), &job, &error))?;
    let task: Task = serde_json::from_slice(&bytes).map_err(|error| Problem::io(tr("parse"), &job, &error))?;
    let failed = |error| Problem::io(tr("lock"), &run, &error);
    let held = Held::acquire(open_lock(&run.join(LOCK))?, LOCK_ATTEMPTS).map_err(failed)?;
    let _held = held.ok_or_else(|| Problem::Refused(tr("This run is already in progress").to_owned()))?;
    let path = run.join(LOG);
    let mut log = File::options()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|error| Problem::io(tr("open"), &path, &error))?;
    let stop = run.join(STOP);
    let waiting = run.join(WAITING);
    let place = Place { id, directory: &task.directory, log: &path, stop: &stop, waiting: &waiting };
    let mut tries = 0;
    let end = loop {
        let done = if task.limits.queue {
            queued::attempt(&place, &task.command, task.limits.timeout_seconds)
        } else {
            attempt(&task, &log, Some(&stop))
        };
        let end = match done {
            Ok(end) => end,
            Err(problem) => {
                drop(writeln!(log, "{problem}"));
                End::Exit(127)
            }
        };
        if end.succeeded() || end == End::Stopped || stop.exists() || tries >= task.limits.retries {
            break end;
        }
        tries = tries.saturating_add(1);
        drop(writeln!(log, "{}", trf!("── {end}, retry {tries} ──", end = end.label(), tries)));
    };
    save(&run.join(RESULT), &end)?;
    notify(&task, end);
    Ok(())
}
