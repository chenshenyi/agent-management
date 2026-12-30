//! 背景執行一個指令（快速指令、worktree 的準備步驟）：另外起一個本程式的行程照顧它（逾時、重試、記錄、通知），視窗關掉也不受影響。
//! 每次執行一個資料夾：`state/quick/<代號>/<開始時間>/`。

pub(super) mod runner;

use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::thread;
use std::time::Duration;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::approval;
use super::heavy::{self, Turn};
use crate::actions::{Context, executable};
use crate::model::background::{End, Limits, Notify, State};
use crate::model::heavy::{Origin, clock};
use am_core::file;
use am_core::locale::tr;
use am_core::lock::Held;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use runner::{LOCK, RESULT};

const JOB: &str = "job.json";
const LOG: &str = "output.log";
/// 有這個檔就停下來
const STOP: &str = "stop";
/// 排進佇列、還沒輪到時有這個檔
const WAITING: &str = "waiting";
/// 排進佇列的輪到時建立，修改時間就是開始跑的時間
const STARTED: &str = "started";
/// 看輸出時最多往回讀多少
const TAIL_BYTES: u64 = 64 * 1024;
/// 留最近幾次的記錄
const KEPT: usize = 10;

const START_ATTEMPTS: u32 = 100;
const LOCK_ATTEMPTS: u32 = 40;
/// 強制結束之後，照顧它的行程還要一點時間收尾
const STOP_ATTEMPTS: u32 = 200;

/// 排程前的檢查指令最多跑多久
const CHECK_LIMIT: Duration = Duration::from_secs(60);

/// 這一次要跑什麼；之後改定義不影響已經開始的
#[derive(Debug, Serialize, Deserialize)]
struct Task {
    name: String,
    command: String,
    directory: PathBuf,
    limits: Limits,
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
    /// 佇列裡輪到它、與結束的時間（Unix 秒）
    pub began: Option<i64>,
    pub ended: Option<i64>,
}

impl Run {
    /// 跑了幾秒；還沒輪到、沒有排隊的是 `None`
    pub fn ran(&self, now: i64) -> Option<i64> {
        let until = match self.state {
            State::Running => now,
            State::Waiting | State::Ended(_) | State::Interrupted => self.ended?,
        };
        Some(until.saturating_sub(self.began?).max(0))
    }

    /// `Succeeded · 0:12`
    pub fn label(&self, now: i64) -> String {
        let time = self.ran(now).map(clock);
        [Some(self.state.label()), time].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
}

/// 跟著資料夾、不是使用者存的指令用的代號（準備步驟、AI review）；跟快速指令的 UUID 不會撞在一起
pub(in crate::actions) fn folder_key(kind: &str, directory: &Path) -> String {
    let mut hasher = DefaultHasher::new();
    directory.hash(&mut hasher);
    format!("{kind}-{:016x}", hasher.finish())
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
    runner::attended(&run.join(LOCK))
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
    let changed = |name| Timestamp::try_from(fs::metadata(run.join(name)).ok()?.modified().ok()?).ok();
    Some(Run {
        began: changed(STARTED).map(Timestamp::as_second),
        ended: changed(RESULT).map(Timestamp::as_second),
        state: runner::state(run, || run.join(WAITING).exists()),
        started,
        directory: place(run)?,
        log: run.join(LOG),
    })
}

/// 輸出的最後幾行
pub fn tail(log: &Path, lines: usize) -> Vec<String> {
    runner::tail(log, lines, TAIL_BYTES)
}

/// 有沒有任何一次還在跑
pub fn any_running(context: &Context, id: &str) -> bool {
    runs(&home(context, id)).iter().any(|run| running(run))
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
    let starting = Held::acquire(runner::open_lock(&home.join("start.lock"))?, LOCK_ATTEMPTS).map_err(failed)?;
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
    file::write(&run.join(JOB), &task)?;
    let program = executable()?;
    let mut keeper = paths::command(&program)
        .args(["quick", "keep", id, &moment])
        // 從佇列裡的指令啟動的，自己不佔那個位置
        .env_remove(heavy::TURN_ENV)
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
        thread::sleep(runner::STEP);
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
        thread::sleep(runner::STEP);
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

/// 跑排程前的檢查指令，等它做完；輸出不留
pub(super) fn check(directory: &Path, command: &str) -> Outcome<End> {
    let nowhere = Path::new("/dev/null");
    let log = File::options().write(true).open(nowhere).map_err(|error| Problem::io(tr("open"), nowhere, &error))?;
    // 沒有人能中途停它，時間到就結束
    runner::run(runner::login_shell(command, directory), &log, Some(CHECK_LIMIT), &[])
}

/// 跳系統通知，等它送出（這個行程接著就結束了）；跳不出來不影響結果。移除了「通知」就都不跳
fn notify(context: &Context, task: &Task, end: End) {
    let wanted = match task.limits.notify {
        Notify::Never => false,
        Notify::Failure => !end.succeeded() && end != End::Stopped,
    };
    if wanted && context.enabled("notify") {
        drop(am_notify::script(&task.name, &end.label()).status());
    }
}

fn attempt(task: &Task, log: &File, stops: &[&Path]) -> Outcome<End> {
    let limit = task.limits.timeout_seconds.map(Duration::from_secs);
    runner::run(runner::login_shell(&task.command, &task.directory), log, limit, stops)
}

/// 勾了排隊的：在佇列裡等到輪到才跑，逾時從那時算起
fn queued(context: &Context, id: &str, task: &Task, run: &Path, log: &File) -> Outcome<End> {
    let (stop, waiting) = (run.join(STOP), run.join(WAITING));
    fs::write(&waiting, "").map_err(|error| Problem::io(tr("write"), &waiting, &error))?;
    let card = approval::card_of(id).map(|card| Origin::Card(card.to_owned()));
    let origin = card.unwrap_or_else(|| Origin::Quick(id.to_owned()));
    let turn = Turn::enter(context, &task.directory, &task.command, origin, &run.join(LOG))?;
    // 從佇列那邊停的也算
    let withdrawn = turn.stop_file();
    let stops = [stop.as_path(), &withdrawn];
    let mine = turn.wait(&stops);
    drop(fs::remove_file(&waiting));
    if !mine? {
        return Ok(End::Stopped);
    }
    let marker = run.join(STARTED);
    fs::write(&marker, "").map_err(|error| Problem::io(tr("write"), &marker, &error))?;
    let mut command = runner::login_shell(&task.command, &task.directory);
    command.env(heavy::TURN_ENV, turn.code());
    let limit = task.limits.timeout_seconds.map(Duration::from_secs);
    let end = runner::ended(runner::run(command, log, limit, &stops), log);
    turn.finish(end)?;
    Ok(end)
}

/// `quick keep` 子命令：跑到結束，記下結果
pub fn keep(context: &Context, id: &str, moment: &str) -> Outcome {
    runner::release_inherited();
    let run = home(context, id).join(moment);
    let job = run.join(JOB);
    let bytes = fs::read(&job).map_err(|error| Problem::io(tr("read"), &job, &error))?;
    let task: Task = serde_json::from_slice(&bytes).map_err(|error| Problem::io(tr("parse"), &job, &error))?;
    let failed = |error| Problem::io(tr("lock"), &run, &error);
    let held = Held::acquire(runner::open_lock(&run.join(LOCK))?, LOCK_ATTEMPTS).map_err(failed)?;
    let _held = held.ok_or_else(|| Problem::Refused(tr("This run is already in progress").to_owned()))?;
    let path = run.join(LOG);
    let mut log = runner::open_log(&path)?;
    let stop = run.join(STOP);
    let mut tries = 0;
    let end = loop {
        let done =
            if task.limits.queue { queued(context, id, &task, &run, &log) } else { attempt(&task, &log, &[&stop]) };
        let end = runner::ended(done, &log);
        if end.succeeded() || end == End::Stopped || stop.exists() || tries >= task.limits.retries {
            break end;
        }
        tries = tries.saturating_add(1);
        drop(writeln!(log, "{}", trf!("── {end}, retry {tries} ──", end = end.label(), tries)));
    };
    file::write(&run.join(RESULT), &end)?;
    notify(context, &task, end);
    approval::ran(context, id, end, &path);
    Ok(())
}
