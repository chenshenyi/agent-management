//! 在終端機接手 session，以及停止背景執行。

use std::fs::{self, Permissions};
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime};

use jiff::Timestamp;

use crate::actions::approval::SESSION_ENV;
use crate::actions::{Context, config, executable};
use crate::model::session::Exit;
use crate::model::session::Mode;
use crate::model::session::Session;
use crate::model::session::claude::{self, quote};
use crate::system::claude::supports;
use crate::system::config::SCRIPT_PLACEHOLDER;
use am_core::paths::{self, Local};
use am_core::problem::{Outcome, Problem};

const SCRIPT: &str = "open.command";
const WAIT_STEP: Duration = Duration::from_millis(50);
const WAIT_ATTEMPTS: u32 = 100;

/// 停止背景執行中的 session；沒在跑時什麼都不做
pub fn stop(context: &Context, session: &Session) -> Outcome {
    let Some(holder) = context.store.holder(&session.id)? else {
        return Ok(());
    };
    if holder.mode == Mode::Terminal {
        return Err(Problem::Refused("這個 session 開在終端機裡，請在那邊結束".to_owned()));
    }
    // claude 收到 TERM 後還要一會兒才結束；整組都不見了才能接手，否則兩邊同時寫同一段對話
    let group = format!("-{}", holder.pid);
    for signal in ["TERM", "KILL"] {
        signal_group(signal, &group)?;
        for _ in 0..WAIT_ATTEMPTS {
            if !signal_group("0", &group)? {
                return Ok(());
            }
            thread::sleep(WAIT_STEP);
        }
    }
    Err(Problem::Fatal("停不下背景執行".to_owned()))
}

/// 對行程群組送訊號；群組已經不存在時回傳 `false`
pub(in crate::actions) fn signal_group(signal: &str, group: &str) -> Outcome<bool> {
    Command::new("/bin/kill")
        .args(["-s", signal, "--", group])
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .map_err(|error| Problem::Fatal(format!("執行 kill 失敗：{error}")))
}

/// 開終端機接手。背景還在跑時拒絕，`stop_first` 為真則先停掉
pub fn open(context: &Context, session: &Session, stop_first: bool) -> Outcome {
    session.require_directory().map_err(Problem::Refused)?;
    match context.store.holder(&session.id)?.map(|holder| holder.mode) {
        Some(Mode::Terminal) => return Err(Problem::Refused("這個 session 已經開在終端機裡".to_owned())),
        Some(Mode::Headless) if !stop_first => {
            return Err(Problem::Refused("agent 還在跑；等它結束，或選擇停止後開啟".to_owned()));
        }
        Some(Mode::Headless) => stop(context, session)?,
        None => {}
    }
    let script = context.store.cache_directory(&session.id)?.join(SCRIPT);
    fs::write(&script, script_text(&context.local, &executable()?, &session.id))
        .and_then(|()| fs::set_permissions(&script, Permissions::from_mode(0o700)))
        .map_err(|error| Problem::io("寫入", &script, &error))?;
    launch(&config::config_for(context, &session.directory).terminal.argv(), &script)
}

fn script_text(local: &Local, program: &Path, id: &str) -> String {
    let exports = local
        .environment()
        .map(|(name, value)| format!("export {name}={}", quote(&value.to_string_lossy())))
        .join("\n");
    format!("#!/bin/sh\n{exports}\nexec {} attach {}\n", quote(&program.to_string_lossy()), quote(id))
}

fn launch(command: &[String], script: &Path) -> Outcome {
    if !command.iter().any(|part| part.contains(SCRIPT_PLACEHOLDER)) {
        return Err(Problem::Refused(format!("terminal.command 裡沒有 {SCRIPT_PLACEHOLDER}")));
    }
    let script = script.to_string_lossy();
    let mut parts = command.iter().map(|part| part.replace(SCRIPT_PLACEHOLDER, &script));
    let program = parts.next().ok_or_else(|| Problem::Refused("terminal.command 是空的".to_owned()))?;
    let status = paths::command(&program)
        .args(parts)
        .status()
        .map_err(|error| Problem::Fatal(format!("執行 {program} 失敗：{error}")))?;
    if status.success() { Ok(()) } else { Err(Problem::Fatal(format!("{program} 開終端機失敗（{status}）"))) }
}

/// 在資料夾開一個單純的終端機（不是 session）
pub fn shell(context: &Context, directory: &Path) -> Outcome {
    in_terminal(context, directory, "exec \"${SHELL:-/bin/zsh}\" -l\n")
}

/// 開終端機、進到資料夾，執行一段 `sh` 腳本
pub(in crate::actions) fn in_terminal(context: &Context, directory: &Path, body: &str) -> Outcome {
    if !directory.is_dir() {
        return Err(Problem::Refused(format!("{} 不是資料夾", directory.display())));
    }
    let folder = context.local.cache().join("shell");
    fs::create_dir_all(&folder).map_err(|error| Problem::io("建立", &folder, &error))?;
    // 終端機是非同步開腳本的，每次用不同的檔名，舊的一小時後清掉
    let stale = SystemTime::now().checked_sub(Duration::from_secs(3600));
    for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
        if entry.metadata().and_then(|one| one.modified()).is_ok_and(|time| Some(time) < stale) {
            drop(fs::remove_file(entry.path()));
        }
    }
    let name = format!("shell-{}.command", Timestamp::now().as_nanosecond());
    let script = folder.join(name);
    let text = format!("#!/bin/sh\ncd {} || exit 1\n{body}", quote(&directory.to_string_lossy()));
    fs::write(&script, text)
        .and_then(|()| fs::set_permissions(&script, Permissions::from_mode(0o700)))
        .map_err(|error| Problem::io("寫入", &script, &error))?;
    launch(&config::config_for(context, directory).terminal.argv(), &script)
}

/// 用設定的 App 開資料夾
pub fn folder(context: &Context, directory: &Path) -> Outcome {
    let app = &config::config_for(context, directory).open.folder;
    let status = paths::command("open")
        .args(["-a", app])
        .arg(directory)
        .status()
        .map_err(|error| Problem::Fatal(format!("執行 open 失敗：{error}")))?;
    if status.success() { Ok(()) } else { Err(Problem::Fatal(format!("用 {app} 開啟失敗"))) }
}

/// 把資料夾的完整路徑放進剪貼簿（`pbcopy`），回傳放進去的文字；側欄右鍵與 `copy-path` 共用
pub fn copy_path(directory: &Path) -> Outcome<String> {
    let full = fs::canonicalize(directory).map_err(|error| Problem::io("開啟", directory, &error))?;
    let text = full.display().to_string();
    let mut child = paths::command("pbcopy")
        .env("LANG", "en_US.UTF-8")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|error| Problem::Fatal(format!("執行 pbcopy 失敗：{error}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).map_err(|error| Problem::Fatal(format!("拷貝失敗：{error}")))?;
    }
    let status = child.wait().map_err(|error| Problem::Fatal(format!("拷貝失敗：{error}")))?;
    if status.success() { Ok(text) } else { Err(Problem::Fatal("拷貝失敗".to_owned())) }
}

/// `attach` 子命令：在目前的終端機接手對話，直到 claude 結束
pub fn attach(context: &Context, id: &str) -> Outcome {
    let session = context.store.find(id)?;
    let _lease = context.store.acquire(&session.id, Mode::Terminal)?;
    // 接手就是要來確認的，之前被拒絕的提醒到此為止
    if let Some(exit) = context.store.exit(&session.id)?.filter(|one| !one.denied.is_empty()) {
        context.store.save_exit(&session.id, &Exit { denied: Vec::new(), ..exit })?;
    }
    let config = &claude::for_session(&config::config_for(context, &session.directory).claude, &session);
    let exists = claude::conversation_exists(&context.local.home, &session.id);
    let prompt = context.store.pending(&session.id);
    let stable = supports(&config.program, claude::STABLE_PROMPT_FLAG);
    let mut command = paths::command(&config.program);
    // 外掛旗標要在 `--` 之前
    super::launch_extras(&mut command, context, &config.program);
    command
        .args(claude::terminal_args(config, &session.id, exists, prompt.as_deref(), stable))
        .current_dir(&session.directory)
        .env_remove("CLAUDECODE")
        .env(SESSION_ENV, &session.id);
    let status = command.status();
    // 對話沒建起來（例：信任提示選了離開）就留著，下次開啟再帶一次
    if claude::conversation_exists(&context.local.home, &session.id) {
        context.store.set_pending(&session.id, None)?;
    }
    status.map(drop).map_err(|error| Problem::Fatal(format!("執行 {} 失敗：{error}", config.program)))
}
