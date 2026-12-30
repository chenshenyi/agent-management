//! 刪除前要先停下來的：哪裡在跑它，與怎麼停。停不下來或確認不了就回報原因，呼叫端不刪那一個。

use std::path::Path;
use std::process::id as process_id;
use std::thread;
use std::time::Duration;

use super::{Active, listed};
use crate::actions::session::{open, queue};
use crate::actions::{Context, config, heavy};
use crate::model::session::Mode;
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::process;
use am_core::trf;

/// 停的時候又接著跑起來的話，最多再停幾次
const ATTEMPTS: u32 = 3;
/// claude 收到 TERM 後過幾秒才結束
const WAIT_STEP: Duration = Duration::from_millis(100);
const WAIT_ATTEMPTS: u32 = 100;

/// 一段對話正在哪裡跑
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Running {
    /// 本程式在背景跑
    Background,
    /// 本程式開的終端機（`attach`）
    Terminal,
    /// 別的地方開的 claude，與它的 pid
    Outside(u32),
    /// 別的地方開著，但認不出是哪個行程：停不了
    Unidentified,
}

/// 先看本程式的鎖（背景執行的 claude 也列在 `claude agents` 裡），再看 Claude Code 的清單
pub(super) fn find(context: &Context, id: &str, listed: &[Active]) -> Outcome<Option<Running>> {
    let holder = context.store.holder(id)?.map(|holder| holder.mode);
    Ok(match holder {
        Some(Mode::Headless) => Some(Running::Background),
        Some(Mode::Terminal) => Some(Running::Terminal),
        None => listed
            .iter()
            .find(|one| one.session == id)
            .map(|one| one.pid.map_or(Running::Unidentified, Running::Outside)),
    })
}

fn refused(message: &str) -> Problem {
    Problem::Refused(message.to_owned())
}

/// 停下來並確定沒有任何地方還在跑它。排隊中的訊息一起清掉，停不下來才放回去
pub(super) fn stop(context: &Context, directory: &Path, session: Option<&Session>, id: &str) -> Outcome {
    let ours = context.store.holder(id)?.is_some();
    if let Some(session) = session {
        if ours {
            stop_ours(context, session)?;
        }
        heavy::stop_session(context, id)?;
    }
    stop_outside(context, directory, id, ours)
}

fn stop_ours(context: &Context, session: &Session) -> Outcome {
    let taken = queue::take(context, &session.id)?;
    let mut outcome = Ok(());
    for _ in 0..ATTEMPTS {
        outcome = open::stop(context, session);
        if context.store.holder(&session.id)?.is_none() {
            // 鎖放開就是停了；「別處開著」由 [`stop_outside`] 處理
            return Ok(());
        }
    }
    queue::put_back(context, &session.id, taken)?;
    outcome.and_then(|()| Err(refused(tr("It could not be stopped"))))
}

/// `ours` 是剛停掉的是不是本程式的：那樣的話鎖已經說明停了，清單問不到不算失敗
fn stop_outside(context: &Context, directory: &Path, id: &str, ours: bool) -> Outcome {
    let unknown = || refused(tr("Claude Code could not be asked whether it is still running"));
    let found = match listed(context, directory) {
        Some(found) => found,
        None if ours => return Ok(()),
        None => return Err(unknown()),
    };
    let mine: Vec<&Active> = found.iter().filter(|one| one.session == id).collect();
    for one in &mine {
        let pid = one.pid.ok_or_else(|| {
            refused(tr("It is open in Claude Code, and its process cannot be identified; end it there first"))
        })?;
        end(context, directory, id, pid)?;
    }
    if mine.is_empty() {
        return Ok(());
    }
    let after = listed(context, directory).ok_or_else(unknown)?;
    if after.iter().any(|one| one.session == id) {
        return Err(refused(tr("It is still open in Claude Code after stopping it; end it there first")));
    }
    Ok(())
}

/// 送訊號前再確認一次：清單上那個 pid 還是同一段對話，而且行程還是 claude。只送 TERM
fn end(context: &Context, directory: &Path, id: &str, pid: u32) -> Outcome {
    let now = listed(context, directory)
        .ok_or_else(|| refused(tr("Claude Code could not be asked whether it is still running")))?;
    if !now.iter().any(|one| one.session == id && one.pid == Some(pid)) {
        // 不在清單上了就是自己結束了；換了行程的不猜
        return if now.iter().any(|one| one.session == id) {
            Err(refused(tr("It moved to another process while being stopped; try again")))
        } else {
            Ok(())
        };
    }
    if pid <= 1 || pid == process_id() || !is_claude(context, directory, pid) {
        return Err(Problem::Refused(trf!("Process {pid} does not look like Claude Code, so it was not stopped", pid)));
    }
    let target = pid.to_string();
    process::signal("TERM", &target)?;
    for _ in 0..WAIT_ATTEMPTS {
        if !process::signal("0", &target)? {
            return Ok(());
        }
        thread::sleep(WAIT_STEP);
    }
    Err(Problem::Refused(trf!("Process {pid} did not end; close its terminal yourself", pid)))
}

/// Claude Code 把行程名稱設成 `claude`（經 node 安裝的也是）；設定成別的執行檔時用它的檔名
fn is_claude(context: &Context, directory: &Path, pid: u32) -> bool {
    let output = paths::command("/bin/ps").args(["-o", "command=", "-p", &pid.to_string()]).output();
    let Ok(output) = output else {
        return false;
    };
    let command = String::from_utf8_lossy(&output.stdout);
    let program = config::config_for(context, directory).claude.program;
    let named = |path: &str| Path::new(path).file_name().map(|name| name.to_string_lossy().into_owned());
    let first = command.split_whitespace().next().and_then(named);
    first.is_some_and(|first| first == "claude" || Some(first) == named(&program))
}
