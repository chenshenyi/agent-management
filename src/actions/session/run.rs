//! 無頭執行：背景起一個本程式的 `run` 子命令，由它持有鎖、執行 claude、記下結束狀態。

use std::fs::{self, File};
use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::process::Stdio;
use std::thread;
use std::time::Duration;

use crate::actions::{Context, executable};
use crate::model::session::{
    Exit, Mode, Session, claude,
    store::{LOG, PROMPT},
};
use crate::system::claude::supports;
use crate::system::paths;
use crate::system::problem::{Outcome, Problem};

const SETTINGS: &str = "settings.json";
const WAIT_STEP: Duration = Duration::from_millis(50);
const WAIT_ATTEMPTS: u32 = 100;

/// 給 session 一段提示詞並在背景執行；session 使用中時拒絕
pub fn start(context: &Context, session: &Session, prompt: &str) -> Outcome {
    let store = &context.store;
    if store.holder(&session.id)?.is_some() {
        return Err(Problem::Refused("這個 session 正在使用中".to_owned()));
    }
    session.require_directory().map_err(Problem::Refused)?;
    super::past::ensure_idle(context, &session.id)?;
    store.clear_outcome(&session.id)?;
    let prompt_file = store.data_directory(&session.id).join(PROMPT);
    fs::write(&prompt_file, prompt).map_err(|error| Problem::io("寫入", &prompt_file, &error))?;

    let program = executable()?;
    let mut child = paths::command(&program)
        .args(["run", &session.id])
        // 自成行程群組：關掉視窗或終端機不影響它，停止時整組一起結束
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| Problem::io("啟動", &program, &error))?;
    let reaper = thread::spawn(move || child.wait());
    for _ in 0..WAIT_ATTEMPTS {
        if store.holder(&session.id)?.is_some() || store.exit(&session.id)?.is_some() {
            return Ok(());
        }
        if reaper.is_finished() {
            break;
        }
        thread::sleep(WAIT_STEP);
    }
    Err(Problem::Fatal("背景執行沒有啟動".to_owned()))
}

/// `run` 子命令：執行到 claude 結束
pub fn execute(context: &Context, id: &str) -> Outcome {
    let session = context.store.find(id)?;
    let _lease = context.store.acquire(&session.id, Mode::Headless)?;
    let result = run_claude(context, &session);
    let code = *result.as_ref().unwrap_or(&None);
    context.store.save_exit(&session.id, &Exit { code })?;
    result.map(drop)
}

fn run_claude(context: &Context, session: &Session) -> Outcome<Option<i32>> {
    let directory = context.store.state_directory(&session.id);
    let log_path = directory.join(LOG);
    let mut log = File::options()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|error| Problem::io("開啟", &log_path, &error))?;
    let outcome = spawn_and_wait(context, session, &log);
    if let Err(problem) = &outcome {
        writeln!(log, "{problem}").map_err(|error| Problem::io("寫入", &log_path, &error))?;
    }
    outcome
}

fn spawn_and_wait(context: &Context, session: &Session, log: &File) -> Outcome<Option<i32>> {
    let settings_file = context.store.cache_directory(&session.id)?.join(SETTINGS);
    fs::write(&settings_file, claude::settings(&executable()?, &session.id, true))
        .map_err(|error| Problem::io("寫入", &settings_file, &error))?;
    let prompt_file = context.store.data_directory(&session.id).join(PROMPT);
    let prompt = fs::read(&prompt_file).map_err(|error| Problem::io("讀取", &prompt_file, &error))?;

    let config = &context.config.claude;
    let exists = claude::conversation_exists(&context.local.home, &session.id);
    let stable = supports(&config.program, claude::STABLE_PROMPT_FLAG);
    let duplicate = |error| Problem::Fatal(format!("無法寫入執行記錄：{error}"));
    let mut command = paths::command(&config.program);
    command
        .args(claude::headless_args(config, &settings_file, &session.id, exists, stable))
        .current_dir(&session.directory)
        .env_remove("CLAUDECODE")
        .stdin(Stdio::piped())
        .stdout(log.try_clone().map_err(duplicate)?)
        .stderr(log.try_clone().map_err(duplicate)?);
    let failed = |error| Problem::Fatal(format!("執行 {} 失敗：{error}", config.program));
    let mut child = command.spawn().map_err(failed)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&prompt).map_err(failed)?;
    }
    child.wait().map(|status| status.code()).map_err(failed)
}
