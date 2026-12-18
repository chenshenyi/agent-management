//! token 用量與訂閱額度；視窗與命令列都呼叫這裡。

use std::fs::{self, File};
use std::process::{self, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::Context;
use crate::model::session::claude;
use crate::model::usage::{Report, Scanner, quota};
use crate::system::claude::supports;
use crate::system::paths;

/// 查額度最多等多久
const QUOTA_TIMEOUT: Duration = Duration::from_secs(30);
const QUOTA_POLL: Duration = Duration::from_millis(50);

pub fn report(context: &Context, scanner: &mut Scanner, days: u16) -> Report {
    scanner.scan(&claude::config_directory(&context.local.home));
    let now = Timestamp::now();
    let mut report = scanner.report(now.to_zoned_datetime(TimeZone::system()).date(), days);
    report.quota = quota::load(&context.local.state(), now.as_second());
    for limit in report.quota.iter_mut().flat_map(|one| &mut one.limits) {
        limit.tokens = scanner.since(limit.starts_at(), limit.model.as_deref());
    }
    report
}

/// 查額度失敗
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaError {
    pub reason: String,
    /// `/usage` 被送給模型了：不可以再自動重查
    pub spent: bool,
}

impl From<String> for QuotaError {
    fn from(reason: String) -> Self {
        Self { reason, spent: false }
    }
}

/// 向 claude 查目前的額度並記下來。會啟動一次 claude（約 1 秒），不呼叫模型
pub fn refresh_quota(context: &Context) -> Result<(), QuotaError> {
    let program = &context.config.claude.program;
    // 太舊的版本可能把 `/usage` 當成提示詞送給模型
    if !supports(program, "--safe-mode") {
        return Err("claude 跑不起來或版本太舊".to_owned().into());
    }
    let directory = context.local.cache().join("quota");
    fs::create_dir_all(&directory).map_err(|error| format!("建立 {} 失敗：{error}", directory.display()))?;
    let path = directory.join(format!("output.{}.jsonl", process::id()));
    let failed = |error| format!("執行 {program} 失敗：{error}");
    // 寫進檔案而不是管線，等的時候才不會卡在緩衝區滿了
    let output = File::create(&path).map_err(failed)?;
    let mut child = paths::command(program)
        .args(["-p", "/usage", "--output-format", "stream-json", "--verbose"])
        .args(["--no-session-persistence", "--safe-mode", "--tools", "", "--model", "haiku"])
        .current_dir(&directory)
        .env_remove("CLAUDECODE")
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(Stdio::null())
        .spawn()
        .map_err(failed)?;
    let started = Instant::now();
    while child.try_wait().map_err(failed)?.is_none() {
        if started.elapsed() > QUOTA_TIMEOUT {
            drop(child.kill());
            drop(child.wait());
            return Err("查額度逾時".to_owned().into());
        }
        thread::sleep(QUOTA_POLL);
    }
    let text = fs::read_to_string(&path).map_err(failed)?;
    drop(fs::remove_file(&path));
    if quota::went_to_model(&text) {
        let reason = "這個版本的 claude 把 /usage 送給了模型，已停止自動查詢".to_owned();
        return Err(QuotaError { reason, spent: true });
    }
    let found = quota::parse(&text, Timestamp::now().as_second())
        .ok_or_else(|| "claude 沒有回報額度（要訂閱帳號）".to_owned())?;
    Ok(quota::save(&context.local.state(), &found).map_err(|error| format!("記錄額度失敗：{error}"))?)
}

fn local(seconds: i64, format: &str) -> String {
    Timestamp::from_second(seconds)
        .map_or_default(|time| time.to_zoned_datetime(TimeZone::system()).strftime(format).to_string())
}

/// Unix 秒 → 本地時間的 `月-日 時:分`
pub fn clock(seconds: i64) -> String {
    local(seconds, "%m-%d %H:%M")
}

/// 查詢時間，帶秒
pub fn stamp(seconds: i64) -> String {
    local(seconds, "%m-%d %H:%M:%S")
}

/// `12-18 12:30 重置（還有 1 小時 5 分）`
pub fn resets(at: i64, now: i64) -> String {
    let minutes = at.saturating_sub(now).max(0).checked_div(60).unwrap_or_default();
    let hours = minutes.checked_div(60).unwrap_or_default();
    let rest = minutes.checked_rem(60).unwrap_or_default();
    let left = match hours {
        0 => format!("{rest} 分"),
        1..24 => format!("{hours} 小時 {rest} 分"),
        _ => format!("{} 天", hours.checked_div(24).unwrap_or_default()),
    };
    format!("{} 重置（還有 {left}）", clock(at))
}
