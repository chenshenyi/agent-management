//! 問 `claude` 命令支援什麼：旗標是新版才有的，舊版不認得會整個執行失敗，所以先看 `--help`。

use std::collections::HashMap;
use std::fs::{self, File};
use std::path::Path;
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

/// 跑一次 claude，回傳它的輸出；超過 `limit` 就停掉。輸出先寫進 `directory` 裡的檔案，等的時候才不會卡在管線
pub fn capture_within(mut command: Command, directory: &Path, limit: Duration) -> Result<String, String> {
    let number = CAPTURES.fetch_add(1, Ordering::Relaxed);
    let path = directory.join(format!("output.{}.{number}.jsonl", process::id()));
    let failed = |error| trf!("Could not run claude: {error}", error);
    let output = File::create(&path).map_err(failed)?;
    let mut child = command.stdin(Stdio::null()).stdout(output).stderr(Stdio::null()).spawn().map_err(failed)?;
    let started = Instant::now();
    while child.try_wait().map_err(failed)?.is_none() {
        if started.elapsed() > limit {
            drop(child.kill());
            drop(child.wait());
            return Err(tr("claude did not respond").to_owned());
        }
        thread::sleep(POLL);
    }
    let text = fs::read_to_string(&path).map_err(failed)?;
    drop(fs::remove_file(&path));
    Ok(text)
}
