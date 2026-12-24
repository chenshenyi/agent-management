//! 跑一個指令到結束：輸出寫進檔案，時間到或有人要它停時結束整個行程群組。背景執行與佇列都用這裡。

use std::env;
use std::fs::{self, File};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use nix::unistd::close;

use crate::model::background::{End, State};
use am_core::file;
use am_core::locale::tr;
use am_core::lock;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::process;
use am_core::trf;

/// 照顧它的行程持有
pub const LOCK: &str = "run.lock";
/// 做完才有；修改時間就是結束時間
pub const RESULT: &str = "result.json";
pub const STEP: Duration = Duration::from_millis(50);
/// 要它結束後等多久才強制結束
const PATIENCE: Duration = Duration::from_secs(5);

/// 關掉繼承來的檔案。呼叫的一方可能帶著沒標記「不繼承」的管線，照顧指令的行程活得比它久，一直握著的話，
/// 等管線關閉的那一邊就跟著等到指令做完。只在照顧的行程一開始、自己還沒開任何檔案時呼叫
pub fn release_inherited() {
    let entries = fs::read_dir("/dev/fd").into_iter().flatten().flatten();
    let numbers: Vec<i32> = entries.filter_map(|entry| entry.file_name().to_str()?.parse().ok()).collect();
    for number in numbers.into_iter().filter(|number| *number > 2) {
        // 讀清單時用的那個已經關了，會失敗，不影響
        close(number).unwrap_or_default();
    }
}

/// 使用者自己寫的指令，照他的 shell 解讀
pub fn login_shell(command: &str, directory: &Path) -> Command {
    let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_owned());
    let mut made = paths::command(&shell);
    made.args(["-lc", command]).current_dir(directory);
    made
}

/// `stops` 裡有任何一個檔案就停下來
pub fn run(mut command: Command, log: &File, limit: Option<Duration>, stops: &[&Path]) -> Outcome<End> {
    let copy = || log.try_clone().map_err(|error| Problem::Fatal(trf!("Could not write the log: {error}", error)));
    let program = command.get_program().to_string_lossy().into_owned();
    let failed = |error| Problem::Fatal(trf!("Could not run {program}: {error}", program, error));
    let mut child =
        command.process_group(0).stdin(Stdio::null()).stdout(copy()?).stderr(copy()?).spawn().map_err(failed)?;
    let began = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            let code = status.code().unwrap_or_else(|| 128_i32.saturating_add(status.signal().unwrap_or_default()));
            return Ok(End::Exit(code));
        }
        let wanted = if stops.iter().any(|stop| stop.exists()) {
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

/// 先請整個群組結束，不聽再強制。`child` 要一邊收，否則群組一直都在
fn end(child: &mut Child) -> Outcome {
    let group = format!("-{}", child.id());
    for signal in ["TERM", "KILL"] {
        process::signal(signal, &group)?;
        let began = Instant::now();
        while began.elapsed() < PATIENCE {
            let gone = child.try_wait().is_ok_and(|status| status.is_some());
            if gone && !process::signal("0", &group)? {
                return Ok(());
            }
            thread::sleep(STEP);
        }
    }
    Err(Problem::Fatal(tr("Could not stop the background command").to_owned()))
}

/// 輸出的最後幾行；最多往回讀 `bytes`，輸出很長也不慢
pub fn tail(log: &Path, lines: usize, bytes: u64) -> Vec<String> {
    let read = || -> io::Result<String> {
        let mut file = File::open(log)?;
        let size = file.metadata()?.len();
        file.seek(SeekFrom::Start(size.saturating_sub(bytes)))?;
        let mut found = Vec::new();
        file.take(bytes).read_to_end(&mut found)?;
        Ok(String::from_utf8_lossy(&found).into_owned())
    };
    let text = read().unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all.iter().skip(all.len().saturating_sub(lines)).map(|&line| line.to_owned()).collect()
}

/// 有沒有行程照顧著：它持有這個鎖檔
pub fn attended(lock: &Path) -> bool {
    File::open(lock).is_ok_and(|file| lock::is_held(&file).unwrap_or(true))
}

pub fn open_lock(path: &Path) -> Outcome<File> {
    let opened = File::options().create(true).truncate(false).write(true).open(path);
    opened.map_err(|error| Problem::io(tr("open"), path, &error))
}

pub fn open_log(path: &Path) -> Outcome<File> {
    let opened = File::options().create(true).append(true).open(path);
    opened.map_err(|error| Problem::io(tr("open"), path, &error))
}

/// 一次執行的狀態；`waiting` 是還沒輪到的記號
pub fn state(run: &Path, waiting: impl FnOnce() -> bool) -> State {
    // 先看鎖再看結果：反過來的話，剛好在中間結束會被當成中斷
    if attended(&run.join(LOCK)) {
        return if waiting() { State::Waiting } else { State::Running };
    }
    file::read(&run.join(RESULT)).ok().flatten().map_or(State::Interrupted, State::Ended)
}

/// 跑不起來的原因寫進記錄，當成找不到指令
pub fn ended(outcome: Outcome<End>, mut log: &File) -> End {
    outcome.unwrap_or_else(|problem| {
        drop(writeln!(log, "{problem}"));
        End::Exit(127)
    })
}
