//! 問 `claude` 命令支援什麼：旗標是新版才有的，舊版不認得會整個執行失敗，所以先看 `--help`。

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use super::paths;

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
