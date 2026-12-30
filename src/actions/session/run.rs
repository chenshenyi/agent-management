//! 無頭執行：背景起一個本程式的 `run` 子命令，由它持有鎖、執行 claude、記下結束狀態。

use std::fs::{self, File};
use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use jiff::Timestamp;

use crate::actions::conversation::context::remember;
use crate::actions::conversation::{modes, plan};
use crate::actions::session::SESSION_ENV;
use crate::actions::worktree::trace;
use crate::actions::{Context, config, executable};
use crate::model::session::Exit;
use crate::model::session::Mode;
use crate::model::session::Session;
use crate::model::session::claude;
use crate::model::session::hooked::Blocked;
use crate::model::session::queue;
use crate::model::session::store::{LOG, OUTPUT, PROMPT};
use crate::system::claude::supports;
use crate::system::clock;
use crate::system::config::Claude;
use am_chat::approval;
use am_chat::context::window;
use am_core::locale::{Msg, msg, tr};
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_usage::limits;

const WAIT_STEP: Duration = Duration::from_millis(50);
const WAIT_ATTEMPTS: u32 = 100;
/// 等額度時多久看一次時間；看牆上時間，電腦睡過也不會多等
const LIMIT_POLL: Duration = Duration::from_secs(15);
/// 重置時間之後再多等一下，避免剛好早一步
const LIMIT_MARGIN: i64 = 60;
/// 同一次執行最多接著做幾次，避免一直失敗一直重來
const LIMIT_RETRIES: u32 = 5;
const CONTINUE: Msg = msg("You were just cut off by the usage limit. Please finish what is left.");

/// 能不能在背景開始一輪；不能就拒絕。要在存快照、改附件權限這些事之前看
pub(super) fn ready(context: &Context, session: &Session) -> Outcome {
    if context.store.holder(&session.id)?.is_some() {
        return Err(Problem::Refused(tr("This session is in use").to_owned()));
    }
    session.require_directory().map_err(Problem::Refused)?;
    super::past::ensure_idle(context, &session.directory, &session.id)
}

/// 給 session 一段提示詞並在背景執行；先過了 [`ready`]
pub(super) fn start(context: &Context, session: &Session, prompt: &str) -> Outcome {
    let store = &context.store;
    store.clear_outcome(&session.id)?;
    let prompt_file = store.data_directory(&session.id).join(PROMPT);
    fs::write(&prompt_file, prompt).map_err(|error| Problem::io(tr("write"), &prompt_file, &error))?;

    let program = executable()?;
    let mut child = paths::command(&program)
        .args(["run", &session.id])
        // 自成行程群組：關掉視窗或終端機不影響它，停止時整組一起結束
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| Problem::io(tr("start"), &program, &error))?;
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
    Err(Problem::Fatal(tr("The background run did not start").to_owned()))
}

/// `run` 子命令：執行到 claude 結束
pub fn execute(context: &Context, id: &str) -> Outcome {
    let mut session = context.store.find(id)?;
    let lease = context.store.acquire(&session.id, Mode::Headless)?;
    // 一輪成功就接著送排隊中的訊息；失敗或需要確認時停下來，佇列留著
    let mut retries = 0;
    // 接著做的幾輪裡 hook 擋下的全部留著
    let mut hooked = Vec::new();
    let (result, denied) = loop {
        let mut result = run_claude(context, &session);
        if let Ok(one) = &mut result {
            hooked.append(&mut one.hooked);
        }
        let (code, denied, limited) =
            result.as_ref().map_or((None, Vec::new(), None), |one| (one.code, one.denied.clone(), one.limited));
        if let Some(resets_at) = limited
            && config::config_for(context, &session.directory).claude.on_limit == "resume"
            && retries < LIMIT_RETRIES
        {
            retries += 1;
            wait_for_limit(context, &session, resets_at)?;
            session = context.store.find(id)?;
            continue;
        }
        // 持有佇列鎖直到放掉 run.lock，這段期間送的訊息才不會排進已經沒人收的佇列
        let _queue = queue::lock(&context.store, &session.id)?;
        // 計畫等使用者看：排隊中的先不送，不然還沒看就接著做別的
        let planned = result.as_ref().is_ok_and(|one| one.plan.is_some()) && code == Some(0);
        if let Ok(Finished { plan: Some(text), .. }) = &result {
            plan::save(context, &session.id, text)?;
        }
        if code == Some(0) && denied.is_empty() && !planned {
            session = context.store.find(id)?;
            match super::queue::prepare_next(context, &session) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(problem) => context
                    .store
                    .append_log(&session.id, &trf!("The queued message was not sent: {problem}", problem))?,
            }
        }
        let exit = Exit { code, denied: denied.clone(), hooked, cut: false, planned };
        context.store.save_exit(&session.id, &exit)?;
        // 放掉鎖才能開終端機接手
        drop(lease);
        break (result, denied);
    };
    if !denied.is_empty() && config::config_for(context, &session.directory).claude.when_denied == "terminal" {
        // 請 claude 再試一次的那句由 `attach` 照 `exit.json` 產生
        super::open::open(context, &session, false)?;
    }
    result.map(drop)
}

/// 一輪的結果
struct Finished {
    code: Option<i32>,
    /// 被拒絕的動作
    denied: Vec<String>,
    hooked: Vec<Blocked>,
    /// 只規劃時寫好的計畫
    plan: Option<String>,
    /// 額度用完時的重置時間（Unix 秒）
    limited: Option<i64>,
}

/// 持有鎖等到額度重置（按停止會整組結束），然後換成「接著做」的提示詞
fn wait_for_limit(context: &Context, session: &Session, resets_at: i64) -> Outcome {
    let store = &context.store;
    let until = resets_at.saturating_add(LIMIT_MARGIN);
    store.set_waiting(&session.id, Some(until))?;
    store.append_log(&session.id, &trf!("Out of quota; continuing after {until}", until = clock::clock(until)))?;
    while Timestamp::now().as_second() < until {
        thread::sleep(LIMIT_POLL);
    }
    store.set_waiting(&session.id, None)?;
    // 對話還沒建起來的話，原本的任務要再給一次
    if claude::conversation_exists(&context.local.home, &session.directory, &session.id) {
        let prompt_file = store.data_directory(&session.id).join(PROMPT);
        fs::write(&prompt_file, CONTINUE.tr()).map_err(|error| Problem::io(tr("write"), &prompt_file, &error))?;
    }
    Ok(())
}

fn run_claude(context: &Context, session: &Session) -> Outcome<Finished> {
    let directory = context.store.state_directory(&session.id);
    let log_path = directory.join(LOG);
    let mut log = File::options()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|error| Problem::io(tr("open"), &log_path, &error))?;
    trace::begin(context, session);
    let ran = spawn_and_wait(context, session, &log);
    if let Err(problem) = trace::settle(context, session) {
        context.store.append_log(&session.id, &problem.to_string())?;
    }
    let outcome = ran.map(|code| {
        let output = context.store.state_directory(&session.id).join(OUTPUT);
        let raw = fs::read_to_string(&output).unwrap_or_default();
        let parsed = claude::parse_output(&raw);
        let limits = limits::parse(&raw);
        if let Some(size) = window(&raw) {
            remember(context, &session.id, size);
        }
        // 記錄裡放人看得懂的回覆；沒有結果的（例：啟動就失敗）只留不是事件的行
        let text = parsed.as_ref().map_or_else(
            || raw.lines().filter(|line| !line.starts_with('{')).collect::<Vec<_>>().join("\n"),
            |one| one.reply.clone(),
        );
        drop(writeln!(log, "{text}"));
        let failed = parsed.as_ref().is_some_and(|one| one.failed);
        drop(super::approval::clear(context, &session.id));
        let limited = limits.filter(|_| failed).and_then(|one| one.exhausted_until());
        // 在本程式回答過的拒絕是使用者決定的，不必再提醒確認
        let asked = config::config_for(context, &session.directory).claude.when_denied == "ask";
        let (denied, hooked, plan) = parsed.map_or_default(|one| (one.denied, one.hooked, one.plan));
        Finished { code, denied: if asked { Vec::new() } else { denied }, hooked, plan, limited }
    });
    if let Err(problem) = &outcome {
        writeln!(log, "{problem}").map_err(|error| Problem::io(tr("write"), &log_path, &error))?;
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

/// 照這個 session 的設定啟動 claude 的命令；確認方式、提示詞與輸出由呼叫端決定
pub fn command(context: &Context, session: &Session) -> Command {
    command_with(context, session, &modes::launch(context, session))
}

/// 同上，但設定由呼叫端給
pub fn command_with(context: &Context, session: &Session, config: &Claude) -> Command {
    let exists = claude::conversation_exists(&context.local.home, &session.directory, &session.id);
    let stable = supports(&config.program, claude::STABLE_PROMPT_FLAG);
    let mut command = paths::command(&config.program);
    // 外掛旗標放在最前面（後面有可變長的 `--add-dir`）
    super::launch_extras(&mut command, context, &config.program, &session.directory);
    super::identify(&mut command, config);
    command
        .args(claude::headless_args(config, &session.id, exists, stable))
        .current_dir(&session.directory)
        .env_remove("CLAUDECODE")
        .env(SESSION_ENV, &session.id);
    command
}

fn spawn_and_wait(context: &Context, session: &Session, log: &File) -> Outcome<Option<i32>> {
    let prompt_file = context.store.data_directory(&session.id).join(PROMPT);
    let prompt = fs::read(&prompt_file).map_err(|error| Problem::io(tr("read"), &prompt_file, &error))?;

    let config = &config::config_for(context, &session.directory).claude;
    let [prompts_flag, _] = claude::NO_PROMPTS;
    let prompts = supports(&config.program, prompts_flag).then_some(claude::NO_PROMPTS);
    // 要在本程式回答時：claude 把確認交給本程式的 MCP 工具，舊版沒有這個旗標就照原本的拒絕
    let asking = config.when_denied == "ask" && supports(&config.program, "--permission-prompt-tool");
    super::approval::clear(context, &session.id)?;
    let duplicate = |error| Problem::Fatal(trf!("Could not write the run record: {error}", error));
    let output_path = context.store.state_directory(&session.id).join(OUTPUT);
    let output = File::create(&output_path).map_err(|error| Problem::io(tr("create"), &output_path, &error))?;
    let mut command = command(context, session);
    command
        .args(if asking {
            approval::args(&executable()?.to_string_lossy(), &session.id).to_vec()
        } else {
            prompts.into_iter().flatten().map(str::to_owned).collect()
        })
        .args(access_args(&context.store.access(&session.id)))
        // 等使用者回答可能很久
        .env("MCP_TOOL_TIMEOUT", "86400000")
        .stdin(Stdio::piped())
        .stdout(output)
        .stderr(log.try_clone().map_err(duplicate)?);
    let failed = |error| Problem::Fatal(trf!("Could not run {program}: {error}", program = config.program, error));
    let mut child = command.spawn().map_err(failed)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&prompt).map_err(failed)?;
    }
    child.wait().map(|status| status.code()).map_err(failed)
}
