//! token 用量的彙總；視窗與命令列都呼叫這裡。

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::Context;
use crate::model::session::claude;
use crate::model::usage::{Report, Scanner, limits};

pub fn report(context: &Context, scanner: &mut Scanner, days: u16) -> Report {
    scanner.scan(&claude::config_directory(&context.local.home));
    let now = Timestamp::now();
    let mut report = scanner.report(now.to_zoned_datetime(TimeZone::system()).date(), days);
    report.limits = limits::load(&context.local.state()).map(|one| one.current(now.as_second()));
    report
}

/// Unix 秒 → 本地時間的 `月-日 時:分`
pub fn clock(seconds: i64) -> String {
    Timestamp::from_second(seconds)
        .map_or_default(|time| time.to_zoned_datetime(TimeZone::system()).strftime("%m-%d %H:%M").to_string())
}

/// 「5 小時 45%（12-18 14:30 重置）」；沒有資料是空字串
pub fn quota(report: &Report) -> String {
    let Some(limits) = &report.limits else {
        return String::new();
    };
    let windows = [("5 小時", limits.five_hour), ("7 天", limits.seven_day)];
    let parts: Vec<String> = windows
        .into_iter()
        .filter_map(|(name, window)| {
            let one = window?;
            Some(format!("{name} {:.0}%（{} 重置）", one.utilization * 100.0, clock(one.resets_at)))
        })
        .collect();
    parts.join(" · ")
}
