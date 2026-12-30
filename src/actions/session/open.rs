//! 在終端機接手 session，以及停止背景執行。

use std::fs::{self, Permissions};
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::thread;
use std::time::{Duration, SystemTime};

use jiff::Timestamp;

use crate::actions::web::terminals;
use crate::actions::worktree::trace;
use crate::actions::{Context, config, executable, heavy};
use crate::model::session::Mode;
use crate::model::session::Session;
use crate::model::session::claude::quote;
use crate::system::config::SCRIPT_PLACEHOLDER;
use am_core::locale::tr;
use am_core::paths::{self, Local};
use am_core::problem::{Outcome, Problem};
use am_core::process;
use am_core::trf;

const SCRIPT: &str = "open.command";
const WAIT_STEP: Duration = Duration::from_millis(50);
const WAIT_ATTEMPTS: u32 = 100;

/// 停下來，等到真的結束、可以在這裡接著用為止：背景執行的停掉，開在終端機裡的結束那一邊。沒人在用時什麼都不做
pub fn stop(context: &Context, session: &Session) -> Outcome {
    end(context, session)?;
    // 背景那一輪跟著整組結束了，它做的 commit 由這裡結算
    trace::settle(context, session)?;
    // 它排進佇列的指令不在它的行程群組裡，另外停
    heavy::stop_session(context, &session.id)
}

fn end(context: &Context, session: &Session) -> Outcome {
    let Some(holder) = context.store.holder(&session.id)? else {
        return Ok(());
    };
    if holder.mode == Mode::Terminal {
        return end_terminal(context, session, &holder.pid.to_string());
    }
    // claude 收到 TERM 後還要一會兒才結束；整組都不見了才能接手，否則兩邊同時寫同一段對話
    let group = format!("-{}", holder.pid);
    for signal in ["TERM", "KILL"] {
        process::signal(signal, &group)?;
        for _ in 0..WAIT_ATTEMPTS {
            if !process::signal("0", &group)? {
                context.store.clear_holder(&session.id);
                return Ok(());
            }
            thread::sleep(WAIT_STEP);
        }
    }
    Err(Problem::Fatal(tr("Could not stop the background run").to_owned()))
}

/// 請終端機裡的 `attach` 結束 claude 並收尾，做完才放開鎖
fn end_terminal(context: &Context, session: &Session, pid: &str) -> Outcome {
    process::signal("TERM", pid)?;
    // `attach` 自己最多等幾秒才強制結束 claude，這裡等得比它久
    for _ in 0..WAIT_ATTEMPTS.saturating_mul(2) {
        let holder = context.store.holder(&session.id)?.map(|holder| holder.mode);
        if holder == Some(Mode::Headless) {
            // 結束了，已經接著送這段期間收到的
            return Ok(());
        }
        if holder.is_none() {
            // 更新前開的終端機不會收尾，claude 可能還在；這時說清楚，不讓兩邊同時寫
            return super::past::ensure_idle(context, &session.directory, &session.id);
        }
        thread::sleep(WAIT_STEP);
    }
    Err(Problem::Fatal(tr("The terminal did not end; close its window yourself").to_owned()))
}

/// 開終端機接手。背景還在跑時拒絕，`stop_first` 為真則先停掉
pub fn open(context: &Context, session: &Session, stop_first: bool) -> Outcome {
    // 已經開在視窗裡的，換過去就好
    let away = context.store.holder(&session.id)?.is_some_and(|holder| holder.mode == Mode::Terminal);
    if away && terminals::show_session(context, &session.id) {
        return Ok(());
    }
    ready(context, session, stop_first)?;
    start(context, session)
}

/// 能不能在終端機接手；不能就拒絕，還沒改任何東西
pub(super) fn ready(context: &Context, session: &Session, stop_first: bool) -> Outcome {
    session.require_directory().map_err(Problem::Refused)?;
    match context.store.holder(&session.id)?.map(|holder| holder.mode) {
        Some(Mode::Terminal) => {
            return Err(Problem::Refused(tr("This session is already open in a terminal").to_owned()));
        }
        Some(Mode::Headless) if !stop_first => {
            return Err(Problem::Refused(
                tr("The agent is still running; wait for it, or choose to stop it and open").to_owned(),
            ));
        }
        Some(Mode::Headless) => stop(context, session)?,
        None => {}
    }
    super::past::ensure_idle(context, &session.directory, &session.id)
}

/// 開終端機跑 `attach`；先過了 [`ready`]
pub(super) fn start(context: &Context, session: &Session) -> Outcome {
    let script = context.store.cache_directory(&session.id)?.join(SCRIPT);
    fs::write(&script, script_text(&context.local, &executable()?, &session.id))
        .and_then(|()| fs::set_permissions(&script, Permissions::from_mode(0o700)))
        .map_err(|error| Problem::io(tr("write"), &script, &error))?;
    if terminals::wanted(context, &session.directory)
        && terminals::run(context, &session.directory, &script, Some(&session.id))
    {
        return Ok(());
    }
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
        return Err(Problem::Refused(trf!(
            "terminal.command does not contain {script_placeholder}",
            script_placeholder = SCRIPT_PLACEHOLDER
        )));
    }
    let script = script.to_string_lossy();
    let mut parts = command.iter().map(|part| part.replace(SCRIPT_PLACEHOLDER, &script));
    let program = parts.next().ok_or_else(|| Problem::Refused(tr("terminal.command is empty").to_owned()))?;
    let status = paths::command(&program)
        .args(parts)
        .status()
        .map_err(|error| Problem::Fatal(trf!("Could not run {program}: {error}", program, error)))?;
    if status.success() {
        Ok(())
    } else {
        Err(Problem::Fatal(trf!("{program} could not open a terminal ({status})", program, status)))
    }
}

/// 在設定的終端機 App 打開資料夾（不是 session）
pub fn shell(context: &Context, directory: &Path) -> Outcome {
    let script = written(context, directory, "exec \"${SHELL:-/bin/zsh}\" -l\n")?;
    launch(&config::config_for(context, directory).terminal.argv(), &script)
}

/// 開終端機、進到資料夾，執行一段 `sh` 腳本；開在哪裡照設定
pub(in crate::actions) fn in_terminal(context: &Context, directory: &Path, body: &str) -> Outcome {
    run_script(context, directory, body, terminals::wanted(context, directory))
}

/// 同上，但不管設定，能開在視窗裡就開在視窗裡
pub(in crate::actions) fn in_window(context: &Context, directory: &Path, body: &str) -> Outcome {
    run_script(context, directory, body, true)
}

fn run_script(context: &Context, directory: &Path, body: &str, here: bool) -> Outcome {
    let script = written(context, directory, body)?;
    if here && terminals::run(context, directory, &script, None) {
        return Ok(());
    }
    launch(&config::config_for(context, directory).terminal.argv(), &script)
}

/// 把要在終端機執行的寫成檔案
fn written(context: &Context, directory: &Path, body: &str) -> Outcome<PathBuf> {
    if !directory.is_dir() {
        return Err(Problem::Refused(trf!("{directory} is not a folder", directory = directory.display())));
    }
    let folder = context.local.cache().join("shell");
    fs::create_dir_all(&folder).map_err(|error| Problem::io(tr("create"), &folder, &error))?;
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
        .map_err(|error| Problem::io(tr("write"), &script, &error))?;
    Ok(script)
}

/// 用設定的 App 開資料夾
pub fn folder(context: &Context, directory: &Path) -> Outcome {
    let app = &config::config_for(context, directory).open.folder;
    let status = paths::command("open")
        .args(["-a", app])
        .arg(directory)
        .status()
        .map_err(|error| Problem::Fatal(trf!("Could not run open: {error}", error)))?;
    if status.success() { Ok(()) } else { Err(Problem::Fatal(trf!("Could not open it with {app}", app))) }
}

/// 把資料夾的完整路徑放進剪貼簿，回傳放進去的文字；側欄右鍵與 `copy-path` 共用
pub fn copy_path(directory: &Path) -> Outcome<String> {
    let full = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    let text = full.display().to_string();
    copy(&text)?;
    Ok(text)
}

/// 把文字放進剪貼簿（`pbcopy`）
pub fn copy(text: &str) -> Outcome {
    let mut child = paths::command("pbcopy")
        .env("LANG", "en_US.UTF-8")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|error| Problem::Fatal(trf!("Could not run pbcopy: {error}", error)))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).map_err(|error| Problem::Fatal(trf!("Could not copy: {error}", error)))?;
    }
    let status = child.wait().map_err(|error| Problem::Fatal(trf!("Could not copy: {error}", error)))?;
    if status.success() { Ok(()) } else { Err(Problem::Fatal(tr("Could not copy").to_owned())) }
}
