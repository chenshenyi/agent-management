//! 無頭執行：背景起一個本程式的 `run` 子命令，由它持有鎖、執行 claude、記下結束狀態。

use std::fs::{self, File};
use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::Stdio;
use std::thread;
use std::time::Duration;

use crate::actions::{Context, executable};
use crate::model::session::queue;
use crate::model::session::{
    Exit, Mode, Session, claude,
    store::{LOG, OUTPUT, PROMPT},
};
use crate::system::claude::supports;
use crate::system::paths;
use crate::system::problem::{Outcome, Problem};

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
    let mut session = context.store.find(id)?;
    let lease = context.store.acquire(&session.id, Mode::Headless)?;
    // 一輪成功就接著送排隊中的訊息；失敗或需要確認時停下來，佇列留著
    let (result, denied) = loop {
        let result = run_claude(context, &session);
        let (code, denied) = result.as_ref().map_or((None, Vec::new()), Clone::clone);
        // 持有佇列鎖直到放掉 run.lock，這段期間送的訊息才不會排進已經沒人收的佇列
        let _queue = queue::lock(&context.store, &session.id)?;
        if code == Some(0) && denied.is_empty() {
            session = context.store.find(id)?;
            match super::queue::prepare_next(context, &session) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(problem) => context.store.append_log(&session.id, &format!("排隊中的訊息沒送出：{problem}"))?,
            }
        }
        context.store.save_exit(&session.id, &Exit { code, denied: denied.clone() })?;
        // 放掉鎖才能開終端機接手
        drop(lease);
        break (result, denied);
    };
    if !denied.is_empty() && context.config.claude.when_denied == "terminal" {
        let prompt = format!(
            "剛才背景執行時，這些動作因為需要確認被拒絕：\n- {}\n請再試一次，我會在這裡確認。",
            denied.join("\n- ")
        );
        context.store.set_pending(&session.id, Some(&prompt))?;
        super::open::open(context, &session, false)?;
    }
    result.map(drop)
}

/// 結束碼與被拒絕的動作
type Finished = (Option<i32>, Vec<String>);

fn run_claude(context: &Context, session: &Session) -> Outcome<Finished> {
    let directory = context.store.state_directory(&session.id);
    let log_path = directory.join(LOG);
    let mut log = File::options()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|error| Problem::io("開啟", &log_path, &error))?;
    let outcome = spawn_and_wait(context, session, &log).map(|code| {
        let output = context.store.state_directory(&session.id).join(OUTPUT);
        let parsed = fs::read_to_string(&output).ok().and_then(|text| claude::parse_output(&text));
        // 記錄裡放人看得懂的回覆；不是 JSON 的（例：啟動就失敗）原樣留著
        let text =
            parsed.as_ref().map_or_else(|| fs::read_to_string(&output).unwrap_or_default(), |one| one.reply.clone());
        drop(writeln!(log, "{text}"));
        (code, parsed.map_or_default(|one| one.denied))
    });
    if let Err(problem) = &outcome {
        writeln!(log, "{problem}").map_err(|error| Problem::io("寫入", &log_path, &error))?;
    }
    outcome
}

/// 附件所在的資料夾；`--add-dir` 是可變長的，放在最後面
fn access_args(directories: &[PathBuf]) -> Vec<String> {
    if directories.is_empty() {
        return Vec::new();
    }
    let mut args = vec!["--add-dir".to_owned()];
    args.extend(directories.iter().map(|one| one.to_string_lossy().into_owned()));
    args
}

fn spawn_and_wait(context: &Context, session: &Session, log: &File) -> Outcome<Option<i32>> {
    let prompt_file = context.store.data_directory(&session.id).join(PROMPT);
    let prompt = fs::read(&prompt_file).map_err(|error| Problem::io("讀取", &prompt_file, &error))?;

    let config = &claude::for_session(&context.config.claude, session);
    let exists = claude::conversation_exists(&context.local.home, &session.id);
    let stable = supports(&config.program, claude::STABLE_PROMPT_FLAG);
    let duplicate = |error| Problem::Fatal(format!("無法寫入執行記錄：{error}"));
    let output_path = context.store.state_directory(&session.id).join(OUTPUT);
    let output = File::create(&output_path).map_err(|error| Problem::io("建立", &output_path, &error))?;
    let mut command = paths::command(&config.program);
    // 外掛旗標放在最前面（後面有可變長的 `--add-dir`）
    super::launch_extras(&mut command, context, &config.program);
    command
        .args(claude::headless_args(config, &session.id, exists, stable))
        .args(access_args(&context.store.access(&session.id)))
        .current_dir(&session.directory)
        .env_remove("CLAUDECODE")
        .stdin(Stdio::piped())
        .stdout(output)
        .stderr(log.try_clone().map_err(duplicate)?);
    let failed = |error| Problem::Fatal(format!("執行 {} 失敗：{error}", config.program));
    let mut child = command.spawn().map_err(failed)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&prompt).map_err(failed)?;
    }
    child.wait().map(|status| status.code()).map_err(failed)
}
