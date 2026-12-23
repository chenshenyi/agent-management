//! 問 `claude` 命令支援什麼：旗標是新版才有的，舊版不認得會整個執行失敗，所以先看 `--help`。

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use am_core::locale::tr;
use am_core::paths;
use am_core::trf;

static ANSWERS: LazyLock<Mutex<HashMap<(String, String), bool>>> = LazyLock::new(Mutex::default);

/// `program --help` 的輸出裡有沒有 `flag`；同一個程式與旗標只問一次。問不到（跑不起來）當作沒有
pub fn supports(program: &str, flag: &str) -> bool {
    let key = (program.to_owned(), flag.to_owned());
    if let Ok(answers) = ANSWERS.lock()
        && let Some(known) = answers.get(&key)
    {
        return *known;
    }
    let help = paths::command(program).arg("--help").output();
    let found = help.is_ok_and(|output| String::from_utf8_lossy(&output.stdout).contains(flag));
    if let Ok(mut answers) = ANSWERS.lock() {
        answers.insert(key, found);
    }
    found
}

/// 查詢最多等多久
const TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(50);
static CAPTURES: AtomicU32 = AtomicU32::new(0);

/// 跑一次不呼叫模型的 claude，回傳它的輸出
pub fn capture(command: Command, directory: &Path) -> Result<String, String> {
    capture_within(command, directory, TIMEOUT)
}

/// 跑一次 claude，回傳它的輸出；超過 `limit` 就停掉
pub fn capture_within(command: Command, directory: &Path, limit: Duration) -> Result<String, String> {
    ask(command, directory, limit, None).map(|answer| answer.text)
}

/// 一次執行的結果
#[derive(Debug)]
pub struct Answer {
    pub success: bool,
    pub text: String,
    /// 寫到 stderr 的
    pub problem: String,
}

impl Answer {
    /// 失敗的原因：它自己說的第一行，什麼都沒說時是一句固定的話
    pub fn reason(&self) -> String {
        let said = self.problem.lines().chain(self.text.lines()).map(str::trim).find(|line| !line.is_empty());
        said.unwrap_or_else(|| tr("claude failed without saying why")).to_owned()
    }
}

/// 跑一次，等它結束；超過 `limit` 就停掉。輸出先寫進 `directory` 裡的檔案，等的時候才不會卡在管線。
/// `input` 從 stdin 給
pub fn ask(mut command: Command, directory: &Path, limit: Duration, input: Option<&str>) -> Result<Answer, String> {
    let number = CAPTURES.fetch_add(1, Ordering::Relaxed);
    let place = |kind: &str| directory.join(format!("output.{}.{number}.{kind}", process::id()));
    let paths = [place("jsonl"), place("error")];
    let answer = wait(&mut command, &paths, limit, input);
    for path in paths {
        drop(fs::remove_file(path));
    }
    answer
}

fn wait(command: &mut Command, paths: &[PathBuf; 2], limit: Duration, input: Option<&str>) -> Result<Answer, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let failed = |error| trf!("Could not run {program}: {error}", program, error);
    let [output, problem] = paths;
    let source = if input.is_some() { Stdio::piped() } else { Stdio::null() };
    command.stdin(source).stdout(File::create(output).map_err(failed)?).stderr(File::create(problem).map_err(failed)?);
    let mut child = command.spawn().map_err(failed)?;
    if let Some((mut stdin, input)) = child.stdin.take().zip(input) {
        let input = input.to_owned();
        // 比管線的緩衝區（64 KB）長時，對方不讀就寫不完，所以不在這裡等。還沒讀就結束的，原因在它的輸出裡
        drop(thread::spawn(move || drop(stdin.write_all(input.as_bytes()))));
    }
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            break status;
        }
        if started.elapsed() > limit {
            drop(child.kill());
            drop(child.wait());
            return Err(trf!("{program} did not respond", program));
        }
        thread::sleep(POLL);
    };
    let read = |path: &Path| fs::read(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).map_err(failed);
    Ok(Answer { success: status.success(), text: read(output)?, problem: read(problem)? })
}
