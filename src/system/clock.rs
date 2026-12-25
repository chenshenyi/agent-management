//! Unix 秒寫成本地時間。

use jiff::Timestamp;
use jiff::tz::TimeZone;

fn local(seconds: i64, format: &str) -> String {
    Timestamp::from_second(seconds)
        .map_or_default(|time| time.to_zoned_datetime(TimeZone::system()).strftime(format).to_string())
}

/// Unix 秒 → 本地時間的 `月/日 時:分`
pub fn clock(seconds: i64) -> String {
    local(seconds, "%m/%d %H:%M")
}

/// Unix 秒 → 本地時間的 `時:分`（額度畫面不列日期）
pub fn time_of_day(seconds: i64) -> String {
    local(seconds, "%H:%M")
}

/// 查詢時間，帶秒
pub fn stamp(seconds: i64) -> String {
    local(seconds, "%H:%M:%S")
}

/// 可以放進檔名的日期與時間
pub fn for_name(seconds: i64) -> String {
    local(seconds, "%Y-%m-%d %H.%M.%S")
}
