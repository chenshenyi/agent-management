//! 吃 CPU、記憶體的指令排成一條隊伍，一次只跑幾個。視窗、命令列、agent 與快速指令都呼叫這裡。
//!
//! 沒有常駐的排程行程：每個指令有一個自己的行程照顧（`heavy keep`，快速指令是它原本那個），輪到了自己開始。
//! 一個指令一個資料夾 `state/heavy/commands/<加入時間>-<代號>/`，狀態由鎖推導，所以照顧它的行程不見了，位置就空出來。

use std::env;
use std::fs;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::background::runner::{self, LOCK, RESULT};
use super::{Context, executable};
use crate::model::background::{End, State};
use crate::model::heavy::{Board, Entry, Origin, Rules};
use am_core::locale::tr;
use am_core::lock::Held;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::{file, trf};

/// plugin 目錄裡的 id
pub const PLUGIN: &str = "heavy";
/// 佇列執行的指令帶著它，值是自己的代號
pub const TURN_ENV: &str = "AGENT_MANAGEMENT_HEAVY";

const COMMAND: &str = "command.json";
/// 還沒有行程照顧時的名字；清單不看它，才不會被當成中斷
const UNATTENDED: &str = "command.partial";
const LOG: &str = "output.log";
/// 輪到時建立，修改時間就是開始時間
const STARTED: &str = "started";
/// 有這個檔就停下來
const STOP: &str = "stop";

/// 做完的留最近幾個
const KEPT: usize = 30;
/// 看輸出時最多往回讀多少
const TAIL_BYTES: u64 = 1024 * 1024;
/// 多久看一次輪到了沒、做完了沒
const POLL: Duration = Duration::from_millis(200);
/// 好幾個 agent 同時排時，每一個都要等前面的起好行程，約 30 秒
const QUEUE_ATTEMPTS: u32 = 1200;
const RUN_ATTEMPTS: u32 = 40;
const START_LIMIT: Duration = Duration::from_secs(10);
/// 停下來最久要兩次等它自己結束（各 5 秒），再加收尾
const STOP_LIMIT: Duration = Duration::from_secs(15);

/// `command.json`。環境變數可能有密鑰，不記
#[derive(Debug, Serialize, Deserialize)]
struct Record {
    command: String,
    directory: PathBuf,
    origin: Origin,
    /// 輸出寫在別處（快速指令寫在它自己的記錄裡）
    log: Option<PathBuf>,
    /// 輪到之後最多跑幾秒
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timeout_seconds: Option<u64>,
}

fn home(context: &Context) -> PathBuf {
    context.local.state().join("heavy")
}

fn rules_file(context: &Context) -> PathBuf {
    home(context).join("queue.json")
}

/// 每個指令的資料夾，先排的在前
fn folders(context: &Context) -> Vec<PathBuf> {
    let entries = fs::read_dir(home(context).join("commands")).into_iter().flatten().flatten();
    let mut found: Vec<PathBuf> = entries.map(|entry| entry.path()).filter(|one| one.join(COMMAND).exists()).collect();
    found.sort();
    found
}

fn state(folder: &Path) -> State {
    runner::state(folder, || !folder.join(STARTED).exists())
}

fn read(folder: &Path) -> Option<Entry> {
    let record: Record = serde_json::from_slice(&fs::read(folder.join(COMMAND)).ok()?).ok()?;
    let (added, code) = folder.file_name()?.to_str()?.split_once('-')?;
    let changed = |name| Timestamp::try_from(fs::metadata(folder.join(name)).ok()?.modified().ok()?).ok();
    Some(Entry {
        code: code.to_owned(),
        command: record.command,
        directory: record.directory,
        origin: record.origin,
        state: state(folder),
        start: changed(STARTED),
        finish: changed(RESULT),
        log: record.log.unwrap_or_else(|| folder.join(LOG)),
        added: added.parse().ok().and_then(|one| Timestamp::from_nanosecond(one).ok()),
        limit: record.timeout_seconds,
    })
}

/// 現在的清單
pub fn board(context: &Context) -> Outcome<Board> {
    let entries = folders(context).iter().filter_map(|folder| read(folder)).collect();
    Ok(Board { rules: file::load(&rules_file(context))?, entries })
}

/// 等到輪到自己改隊伍；一直輪不到是錯誤
fn hold_queue(context: &Context) -> Outcome<Held> {
    let busy = || Problem::Fatal(tr("The queue is busy; try again in a moment").to_owned());
    hold(context, QUEUE_ATTEMPTS)?.ok_or_else(busy)
}

/// 改隊伍要持有的鎖；試 `attempts` 次拿不到是 `None`
fn hold(context: &Context, attempts: u32) -> Outcome<Option<Held>> {
    let path = home(context).join("queue.lock");
    let held = Held::acquire(runner::open_lock(&path)?, attempts);
    held.map_err(|error| Problem::io(tr("lock"), &path, &error))
}

/// 已經在佇列裡執行的指令又來排隊：等的那個位置正被自己佔著，永遠輪不到
pub fn nested(context: &Context) -> bool {
    let entries = || folders(context).into_iter().filter_map(|folder| read(&folder));
    env::var(TURN_ENV).is_ok_and(|code| entries().any(|one| one.code == code && one.state == State::Running))
}

/// 在隊伍的最後加一個，還沒有行程照顧；回傳的鎖丟掉之後才輪得到它
fn append(context: &Context, record: &Record) -> Outcome<(PathBuf, Held)> {
    if record.command.trim().is_empty() {
        return Err(Problem::Refused(tr("There is nothing to run yet").to_owned()));
    }
    if nested(context) {
        return Err(Problem::Refused(
            tr("This already runs inside the queue; run the command directly instead").to_owned(),
        ));
    }
    let commands = home(context).join("commands");
    fs::create_dir_all(&commands).map_err(|error| Problem::io(tr("create"), &commands, &error))?;
    let held = hold_queue(context)?;
    let ended: Vec<PathBuf> = folders(context).into_iter().filter(|one| !state(one).active()).collect();
    for old in ended.iter().take(ended.len().saturating_sub(KEPT.saturating_sub(1))) {
        // 清不掉舊的不影響排新的
        drop(fs::remove_dir_all(old));
    }
    let code: String = Uuid::new_v4().simple().to_string().chars().take(8).collect();
    let folder = commands.join(format!("{}-{code}", Timestamp::now().as_nanosecond()));
    fs::create_dir_all(&folder).map_err(|error| Problem::io(tr("create"), &folder, &error))?;
    file::write(&folder.join(UNATTENDED), record)?;
    Ok((folder, held))
}

/// 排進去，回傳代號。環境變數照目前這個行程的；`limit` 從輪到它起算
pub fn add(
    context: &Context,
    directory: &Path,
    command: &str,
    origin: Origin,
    limit: Option<Duration>,
) -> Outcome<String> {
    let directory = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    let timeout_seconds = limit.map(|one| one.as_secs());
    let record = Record { command: command.to_owned(), directory, origin, log: None, timeout_seconds };
    let (folder, _held) = append(context, &record)?;
    let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let started = detach(&["heavy", "keep", &name, "--detach"]).and_then(|()| {
        let began = Instant::now();
        while !folder.join(COMMAND).exists() {
            if began.elapsed() > START_LIMIT {
                return Err(Problem::Fatal(tr("The background run did not start").to_owned()));
            }
            thread::sleep(runner::STEP);
        }
        Ok(())
    });
    if started.is_err() {
        drop(fs::remove_dir_all(&folder));
    }
    started.map(|()| name.split_once('-').map_or_default(|(_, code)| code.to_owned()))
}

/// 起一個馬上就結束的行程，由它再起真正照顧的那個：
/// agent 的工具逾時會從上往下結束整串子行程，照顧的那個不能接在底下
fn detach(arguments: &[&str]) -> Outcome {
    let program = executable()?;
    let failed = |error| Problem::io(tr("start"), &program, &error);
    let status = keeper(&program, arguments).process_group(0).status().map_err(failed)?;
    if status.success() { Ok(()) } else { Err(Problem::Fatal(tr("The background run did not start").to_owned())) }
}

fn keeper(program: &Path, arguments: &[&str]) -> Command {
    let mut command = paths::command(program);
    command.args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

/// 隊伍裡的一個位置，由目前這個行程照顧；丟掉就放開
#[derive(Debug)]
pub(in crate::actions) struct Turn<'run> {
    context: &'run Context,
    folder: PathBuf,
    _held: Held,
}

impl<'run> Turn<'run> {
    /// 排進去，由目前這個行程照顧，輸出寫在 `log`
    pub(in crate::actions) fn enter(
        context: &'run Context,
        directory: &Path,
        command: &str,
        origin: Origin,
        log: &Path,
    ) -> Outcome<Self> {
        let record = Record {
            command: command.to_owned(),
            directory: directory.to_path_buf(),
            origin,
            log: Some(log.to_path_buf()),
            timeout_seconds: None,
        };
        let (folder, _held) = append(context, &record)?;
        Self::attend(context, folder)
    }

    fn attend(context: &'run Context, folder: PathBuf) -> Outcome<Self> {
        let path = folder.join(LOCK);
        let held = Held::acquire(runner::open_lock(&path)?, RUN_ATTEMPTS)
            .map_err(|error| Problem::io(tr("lock"), &path, &error))?
            .ok_or_else(|| Problem::Refused(tr("This run is already in progress").to_owned()))?;
        let record = folder.join(COMMAND);
        fs::rename(folder.join(UNATTENDED), &record).map_err(|error| Problem::io(tr("write"), &record, &error))?;
        Ok(Self { context, folder, _held: held })
    }

    pub(super) fn stop_file(&self) -> PathBuf {
        self.folder.join(STOP)
    }

    /// 帶進指令的環境變數
    pub(in crate::actions) fn code(&self) -> String {
        let name = self.folder.file_name().unwrap_or_default().to_string_lossy();
        name.split_once('-').map_or_default(|(_, code)| code.to_owned())
    }

    /// 等到輪到自己；先被叫停就離開隊伍、不留紀錄，回傳 `false`
    pub(super) fn wait(&self, stops: &[&Path]) -> Outcome<bool> {
        loop {
            // 整個資料夾不見了也不再等
            if !self.folder.exists() || stops.iter().any(|stop| stop.exists()) {
                // 先拿掉紀錄：鎖檔先不見的話，清單會短暫看成中斷
                drop(fs::remove_file(self.folder.join(COMMAND)));
                drop(fs::remove_dir_all(&self.folder));
                return Ok(false);
            }
            if self.claim(stops)? {
                return Ok(true);
            }
            thread::sleep(POLL);
        }
    }

    /// 前面沒有人在等、又有空位時開始。設定每次重讀，暫停與改個數馬上算數
    fn claim(&self, stops: &[&Path]) -> Outcome<bool> {
        // 別人正在排或開始，下次再看
        let Some(_held) = hold(self.context, 1)? else {
            return Ok(false);
        };
        let rules: Rules = file::load(&rules_file(self.context))?;
        let folders = folders(self.context);
        let states: Vec<(&PathBuf, State)> = folders.iter().map(|one| (one, state(one))).collect();
        let running = states.iter().filter(|(_, state)| *state == State::Running).count();
        let first = states.iter().find(|(_, state)| *state == State::Waiting);
        if rules.paused || running >= rules.parallel || first.is_none_or(|(folder, _)| **folder != self.folder) {
            return Ok(false);
        }
        // 看設定的這段時間可能剛好被叫停
        if stops.iter().any(|stop| stop.exists()) {
            return Ok(false);
        }
        let marker = self.folder.join(STARTED);
        fs::write(&marker, "").map_err(|error| Problem::io(tr("write"), &marker, &error))?;
        Ok(true)
    }

    pub(super) fn finish(self, end: End) -> Outcome {
        file::write(&self.folder.join(RESULT), &end)
    }
}

/// `heavy keep` 子命令：等到輪到，跑到結束，記下結果。`detached` 是再起一個行程做，自己馬上結束
pub fn keep(context: &Context, name: &str, detached: bool) -> Outcome {
    if detached {
        let program = executable()?;
        let spawned = keeper(&program, &["heavy", "keep", name]).spawn();
        return spawned.map(drop).map_err(|error| Problem::io(tr("start"), &program, &error));
    }
    runner::release_inherited();
    let turn = Turn::attend(context, home(context).join("commands").join(name))?;
    let stop = turn.stop_file();
    if !turn.wait(&[&stop])? {
        return Ok(());
    }
    let log = runner::open_log(&turn.folder.join(LOG))?;
    let entry = read(&turn.folder).ok_or_else(|| missing(&turn.code()))?;
    let mut command = Command::new("/bin/sh");
    command.args(["-c", &entry.command]).current_dir(&entry.directory).env(TURN_ENV, &entry.code);
    let limit = entry.limit.map(Duration::from_secs);
    let end = runner::ended(runner::run(command, &log, limit, &[&stop]), &log);
    turn.finish(end)
}

fn missing(code: &str) -> Problem {
    Problem::Refused(trf!("No such command in the queue: {code}", code))
}

pub fn find(context: &Context, code: &str) -> Outcome<Entry> {
    board(context)?.find(code).cloned().ok_or_else(|| missing(code))
}

/// 等它做完，最多等 `limit`；時間到回傳當時的樣子
pub fn wait(context: &Context, code: &str, limit: Duration) -> Outcome<Entry> {
    let began = Instant::now();
    loop {
        let found = find(context, code)?;
        let left = limit.saturating_sub(began.elapsed());
        if !found.state.active() || left.is_zero() {
            return Ok(found);
        }
        thread::sleep(left.min(POLL));
    }
}

/// 還沒輪到的拿掉，在跑的停下來，等到真的結束；已經結束的不動
fn stop_where(context: &Context, wanted: impl Fn(&Entry) -> bool) -> Outcome {
    let chosen = |folder: &PathBuf| read(folder).is_some_and(|one| one.state.active() && wanted(&one));
    let active: Vec<PathBuf> = folders(context).into_iter().filter(chosen).collect();
    for folder in &active {
        // 剛好做完又被清掉時寫不進去，那也算停了
        drop(fs::write(folder.join(STOP), ""));
    }
    let began = Instant::now();
    while active.iter().any(|one| runner::attended(&one.join(LOCK))) {
        if began.elapsed() > STOP_LIMIT {
            return Err(Problem::Fatal(tr("Could not stop the background command").to_owned()));
        }
        thread::sleep(runner::STEP);
    }
    Ok(())
}

pub fn stop(context: &Context, code: &str) -> Outcome {
    stop_where(context, |one| one.code == code)
}

/// 停掉一個 session 時，它排的也不必再跑
pub fn stop_session(context: &Context, id: &str) -> Outcome {
    let own = Origin::Session(id.to_owned());
    stop_where(context, |one| one.origin == own)
}

/// 輸出的最後 `lines` 行
pub fn output(entry: &Entry, lines: usize) -> Vec<String> {
    runner::tail(&entry.log, lines, TAIL_BYTES)
}

/// 清掉做完的
pub fn clear(context: &Context) -> Outcome {
    if !home(context).is_dir() {
        return Ok(());
    }
    let _held = hold_queue(context)?;
    for folder in folders(context).iter().filter(|one| !state(one).active()) {
        fs::remove_dir_all(folder).map_err(|error| Problem::io(tr("delete"), folder, &error))?;
    }
    Ok(())
}

fn change(context: &Context, edit: impl FnOnce(&mut Rules)) -> Outcome {
    file::update(&rules_file(context), &home(context).join("rules.lock"), |rules| {
        edit(rules);
        Ok(())
    })
}

/// 暫停：在跑的做完，不再開始新的
pub fn set_paused(context: &Context, paused: bool) -> Outcome {
    change(context, |rules| rules.paused = paused)
}

/// 一次最多跑幾個；調低時在跑的照樣做完
pub fn set_parallel(context: &Context, count: usize) -> Outcome {
    if count == 0 {
        return Err(Problem::Refused(tr("At least one has to run at a time").to_owned()));
    }
    change(context, |rules| rules.parallel = count)
}

/// 已經在佇列裡時直接執行，回傳結束碼
pub fn run_here(directory: &Path, command: &str) -> Outcome<i32> {
    let failed = |error| Problem::Fatal(trf!("Could not run {program}: {error}", program = "sh", error));
    let status = Command::new("/bin/sh").args(["-c", command]).current_dir(directory).status().map_err(failed)?;
    Ok(status.code().unwrap_or(1))
}
