//! token 用量與訂閱額度；視窗與命令列都呼叫這裡。

use std::fs;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::Context;
use crate::model::session::claude;
use crate::system::claude::{capture, supports};
use am_core::paths;
use am_usage::{Report, Scanner, quota};

pub fn report(context: &Context, scanner: &mut Scanner, days: u16) -> Report {
    scanner.scan(&claude::config_directory(&context.local.home));
    let now = Timestamp::now();
    let mut report = scanner.report(now.to_zoned_datetime(TimeZone::system()).date(), days);
    report.quota = quota::load(&context.local.state(), now.as_second());
    for limit in report.quota.iter_mut().flat_map(|one| &mut one.limits) {
        if let Some(start) = limit.starts_at() {
            limit.tokens = scanner.since(start, limit.model.as_deref());
        }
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
    let mut command = paths::command(program);
    command
        .args(["-p", "/usage", "--output-format", "stream-json", "--verbose"])
        .args(["--no-session-persistence", "--safe-mode", "--tools", "", "--model", "haiku"])
        .current_dir(&directory)
        .env_remove("CLAUDECODE");
    let text = capture(command, &directory)?;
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

/// Unix 秒 → 本地時間的 `月/日 時:分`
pub fn clock(seconds: i64) -> String {
    local(seconds, "%m/%d %H:%M")
}

/// Unix 秒 → 本地時間的 `時:分`（額度畫面不列日期）
fn time_of_day(seconds: i64) -> String {
    local(seconds, "%H:%M")
}

/// 查詢時間，帶秒
pub fn stamp(seconds: i64) -> String {
    local(seconds, "%H:%M:%S")
}

/// 狀態列上的剩餘時間，兩個單位以內：`2d4h`、不到一天 `7h30m`、不到一小時 `12m`
fn relative(seconds: i64) -> String {
    let minutes = seconds.max(0).checked_div(60).unwrap_or_default();
    let hours = minutes.checked_div(60).unwrap_or_default();
    let days = hours.checked_div(24).unwrap_or_default();
    match (days, hours) {
        (0, 0) => format!("{minutes}m"),
        (0, _) => format!("{hours}h{}m", minutes.checked_rem(60).unwrap_or_default()),
        _ => format!("{days}d{}h", hours.checked_rem(24).unwrap_or_default()),
    }
}

/// 一段時間，兩個單位以內：`5 天 5 小時`、`1 小時 5 分`
pub fn span(seconds: i64) -> String {
    let minutes = seconds.max(0).checked_div(60).unwrap_or_default();
    let hours = minutes.checked_div(60).unwrap_or_default();
    let days = hours.checked_div(24).unwrap_or_default();
    let minute = minutes.checked_rem(60).unwrap_or_default();
    let hour = hours.checked_rem(24).unwrap_or_default();
    match (days, hours) {
        (0, 0) => format!("{minute} 分"),
        (0, _) => format!("{hour} 小時 {minute} 分"),
        _ => format!("{days} 天 {hour} 小時"),
    }
}

/// 狀態列上的重置時間：session 是幾點，週額度是還剩多久（`2d4h`）；沒有的是還沒起算
pub fn reset_time(limit: &quota::Limit, now: i64) -> String {
    limit.resets_at.map_or_else(
        || "未起算".to_owned(),
        |resets| if limit.is_session() { time_of_day(resets) } else { relative(resets.saturating_sub(now)) },
    )
}

/// `下次重置 12:30（還有 1 小時 5 分）`、`下次重置在 5 天 5 小時後`
pub fn countdown(limit: &quota::Limit, now: i64) -> String {
    let Some(resets) = limit.resets_at else {
        return "目前沒有進行中的週期，下次使用後起算".to_owned();
    };
    let left = span(resets.saturating_sub(now));
    if limit.is_session() {
        format!("下次重置 {}（還有 {left}）", time_of_day(resets))
    } else {
        format!("下次重置在 {left}後")
    }
}

/// 這一段額度的時間已經過了多少（千分比，0～1000）；還沒起算是 `None`。用量頁的指示線與 [`period`] 的百分比同源
pub fn elapsed_permille(limit: &quota::Limit, now: i64) -> Option<i64> {
    limit.starts_at()?;
    let elapsed = now.saturating_sub(limit.starts_at()?).clamp(0, limit.length());
    elapsed.saturating_mul(1000).checked_div(limit.length())
}

/// `本期 07:30 → 12:30，時間已過 80%`、`本週第 2 天（共 7 天），時間已過 25%`；還沒起算是空字串
pub fn period(limit: &quota::Limit, now: i64) -> String {
    let Some((start, resets)) = limit.starts_at().zip(limit.resets_at) else {
        return String::new();
    };
    let elapsed = now.saturating_sub(start).clamp(0, limit.length());
    let percent = elapsed.saturating_mul(100).checked_div(limit.length()).unwrap_or_default();
    if limit.is_session() {
        format!("本期 {} → {}，時間已過 {percent}%", time_of_day(start), time_of_day(resets))
    } else {
        let day = elapsed.checked_div(24 * 3600).unwrap_or_default().saturating_add(1).min(7);
        format!("本週第 {day} 天（共 7 天），時間已過 {percent}%")
    }
}

#[cfg(test)]
mod tests {
    use super::{countdown, elapsed_permille, period, reset_time};
    use am_usage::Tokens;
    use am_usage::quota::Limit;

    fn limit(kind: &str, resets_at: i64) -> Limit {
        let resets_at = Some(resets_at);
        Limit { kind: kind.to_owned(), percent: 0.0, resets_at, model: None, tokens: Tokens::default() }
    }

    #[test]
    fn session_shows_a_time_and_week_shows_days_without_dates() {
        let day = 24 * 3600;
        // 跨過午夜的 session 只有時間
        let session = limit("session", day + 1800);
        assert_eq!(reset_time(&session, day - 1800).len(), "00:00".len());
        assert!(!countdown(&session, day - 1800).contains('/') && !period(&session, day - 1800).contains('/'));
        for (left, expected) in [(5 * day + 4 * 3600, "5d4h"), (day, "1d0h"), (day - 1, "23h59m"), (90, "1m")] {
            assert_eq!(reset_time(&limit("weekly_all", left), 0), expected, "{left}");
        }
        assert_eq!(period(&limit("weekly_all", 6 * day), 0), "本週第 2 天（共 7 天），時間已過 14%");
        // 週額度長 7 天：還剩 3.5 天就是過了一半；還沒起算沒有值
        assert_eq!(elapsed_permille(&limit("weekly_all", 302_400), 0), Some(500));
        let unstarted = Limit { resets_at: None, ..limit("weekly_all", 0) };
        assert_eq!(elapsed_permille(&unstarted, 0), None);
    }
}
