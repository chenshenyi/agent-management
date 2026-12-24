//! `attach` 子命令：在目前的終端機接手對話，直到 claude 結束。
//! 使用者多半直接關掉視窗，這時整組行程都收到 SIGHUP；要撐過它、等 claude 真的結束、記下停在哪裡，
//! 才放開鎖，視窗那邊馬上就能接著用。

use std::env;
use std::io::{self, Write as _};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use signal_hook::consts::{SIGHUP, SIGTERM};
use signal_hook::flag;

use super::open::signal_group;
use crate::actions::Context;
use crate::actions::conversation::modes;
use crate::actions::session::SESSION_ENV;
use crate::model::session::claude;
use crate::model::session::{Exit, Mode, marks};
use crate::system::claude::supports;
use am_chat::transcripts;
use am_chat::turns::{self, Ending};
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

const STEP: Duration = Duration::from_millis(50);
/// 視窗關掉時 claude 自己也收到通知，先給它這麼久
const GRACE: Duration = Duration::from_secs(1);
/// 要它結束後等多久才強制結束
const PATIENCE: Duration = Duration::from_secs(5);

/// 成功後關掉 macOS「終端機」的那個視窗：腳本結束後它預設留著。視窗裡還有別的分頁就不關
pub(in crate::actions) const CLOSE: &str = r#"on run argv
delay 0.5
tell application "Terminal"
repeat with one in windows
if (count of tabs of one) is 1 and tty of tab 1 of one is item 1 of argv then
close one saving no
return
end if
end repeat
end tell
end run"#;

/// 收到的訊號。用處理函式而不是忽略：忽略會被 claude 繼承，它就不知道視窗關了
struct Signals {
    /// 視窗關了
    closed: Arc<AtomicBool>,
    /// 使用者要在 App 裡接手
    wanted: Arc<AtomicBool>,
}

impl Signals {
    fn listen() -> Outcome<Self> {
        let found = Self { closed: Arc::default(), wanted: Arc::default() };
        for (signal, seen) in [(SIGHUP, &found.closed), (SIGTERM, &found.wanted)] {
            flag::register(signal, Arc::clone(seen))
                .map_err(|error| Problem::Fatal(trf!("Could not listen for signals: {error}", error)))?;
        }
        Ok(found)
    }

    /// 是我們這邊要它結束的，不是它自己結束
    fn asked(&self) -> bool {
        self.wanted.load(Ordering::Relaxed) || self.closed.load(Ordering::Relaxed)
    }

    /// 等 claude 結束；要它停時先請它收尾，等太久才強制
    fn wait(&self, child: &mut Child) -> Outcome<ExitStatus> {
        let failed = |error| Problem::Fatal(trf!("Could not wait for claude: {error}", error));
        let mut since = None;
        let mut asked = false;
        loop {
            if let Some(status) = child.try_wait().map_err(failed)? {
                return Ok(status);
            }
            let wanted = self.wanted.load(Ordering::Relaxed);
            if wanted || self.closed.load(Ordering::Relaxed) {
                let elapsed = since.get_or_insert_with(Instant::now).elapsed();
                if !asked && (wanted || elapsed >= GRACE) {
                    signal_group("TERM", &child.id().to_string())?;
                    asked = true;
                }
                if elapsed >= PATIENCE {
                    child.kill().map_err(failed)?;
                }
            }
            thread::sleep(STEP);
        }
    }
}

/// 對話現在停在哪裡
fn ending(context: &Context, id: &str) -> Ending {
    let config = claude::config_directory(&context.local.home);
    transcripts::find_file(&config, id).map_or_default(|path| turns::ending(&path))
}

/// 關掉 macOS「終端機」的那個視窗；別的終端機 App 照它自己的設定
fn close_window() {
    if env::var_os("TERM_PROGRAM").is_none_or(|name| name != "Apple_Terminal") {
        return;
    }
    let Ok(terminal) = paths::command("tty").stdin(Stdio::inherit()).output() else {
        return;
    };
    let name = String::from_utf8_lossy(&terminal.stdout).trim().to_owned();
    let mut command = paths::command("osascript");
    // 自成行程群組：等這個行程結束才關視窗，不能跟著一起結束
    command.args(["-e", CLOSE, &name]).process_group(0).stdin(Stdio::null());
    drop(command.stdout(Stdio::null()).stderr(Stdio::null()).spawn());
}

pub fn run(context: &Context, id: &str) -> Outcome {
    let session = context.store.find(id)?;
    let signals = Signals::listen()?;
    let _lease = context.store.acquire(&session.id, Mode::Terminal)?;
    super::queue::pause(context, &session)?;
    // 接手就是要來確認的，之前被拒絕的提醒到此為止
    if let Some(exit) = context.store.exit(&session.id)?.filter(|one| !one.denied.is_empty()) {
        context.store.save_exit(&session.id, &Exit { denied: Vec::new(), ..exit })?;
    }
    let config = &modes::launch(context, &session);
    let exists = claude::conversation_exists(&context.local.home, &session.id);
    let prompt = context.store.pending(&session.id);
    let stable = supports(&config.program, claude::STABLE_PROMPT_FLAG);
    let before = ending(context, &session.id);
    let mut command = paths::command(&config.program);
    // 外掛旗標要在 `--` 之前
    super::launch_extras(&mut command, context, &config.program);
    command
        .args(claude::terminal_args(
            config,
            &session.id,
            exists,
            session.permission_mode.as_deref(),
            prompt.as_deref(),
            stable,
        ))
        .current_dir(&session.directory)
        .env_remove("CLAUDECODE")
        .env(SESSION_ENV, &session.id);
    let mut child = command
        .spawn()
        .map_err(|error| Problem::Fatal(trf!("Could not run {program}: {error}", program = config.program, error)))?;
    let ended = signals.wait(&mut child);
    // 對話沒建起來（例：信任提示選了離開）就留著，下次開啟再帶一次
    if claude::conversation_exists(&context.local.home, &session.id) {
        context.store.set_pending(&session.id, None)?;
    } else if prompt.is_some() && !signals.asked() {
        // Claude Code 只叫人再跑一次 claude，那樣就離開這個 session 了
        let kept = tr(
            "The task was not sent, because Claude Code closed before the conversation started. It is kept: open this session in a terminal from Agent Management again and it is sent. If you were asked whether to trust the folder, choose Yes; the option selected at first is No.",
        );
        // 終端機可能已經不在了，寫不出去就算了
        drop(writeln!(io::stderr(), "\n{kept}"));
    }
    // 只是打開看看就維持原本的結果；做了事就以終端機裡的為準
    let after = ending(context, &session.id);
    if after.activity != before.activity {
        let exit = Exit { code: Some(0), cut: after.unfinished, ..Exit::default() };
        context.store.save_exit(&session.id, &exit)?;
    }
    // 結果是在終端機裡看著出來的
    marks::mark_seen(&context.store, &session.id)?;
    if signals.wanted.load(Ordering::Relaxed) {
        close_window();
    }
    ended.map(drop)
}
