//! 時間換成給人看的「多久以前」。

use std::time::{SystemTime, UNIX_EPOCH};

use crate::locale::tr;
use crate::trn;

/// `at`（Unix 秒）離現在多久，照目前的語系；時鐘不準、比現在還晚的當作剛剛
#[must_use]
pub fn ago(at: i64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |one| one.as_secs());
    since(now.saturating_sub(u64::try_from(at).unwrap_or_default()))
}

/// 換單位的界線跟 git 一樣：數字太小時留在小一級的單位（36 小時以內不說成 1 天）
fn since(seconds: u64) -> String {
    let rounded = |unit: u64| seconds.saturating_add(unit.div_euclid(2)).div_euclid(unit);
    let (minutes, hours, days) = (rounded(60), rounded(3600), rounded(86400));
    let (weeks, months) = (rounded(7 * 86400), rounded(30 * 86400));
    if seconds < 60 {
        tr("just now").to_owned()
    } else if minutes < 90 {
        trn!(n = minutes, "{n} minute ago" | "{n} minutes ago")
    } else if hours < 36 {
        trn!(n = hours, "{n} hour ago" | "{n} hours ago")
    } else if days < 14 {
        trn!(n = days, "{n} day ago" | "{n} days ago")
    } else if weeks < 10 {
        trn!(n = weeks, "{n} week ago" | "{n} weeks ago")
    } else if months < 12 {
        trn!(n = months, "{n} month ago" | "{n} months ago")
    } else {
        let years = rounded(365 * 86400);
        trn!(n = years, "{n} year ago" | "{n} years ago")
    }
}

#[cfg(test)]
mod tests {
    use super::{ago, since};

    #[test]
    fn the_unit_grows_with_the_distance() {
        let day = 86400;
        let cases = [
            (0, "just now"),
            (59, "just now"),
            (60, "1 minute ago"),
            (89 * 60, "89 minutes ago"),
            (2 * 3600, "2 hours ago"),
            (35 * 3600, "35 hours ago"),
            (2 * day, "2 days ago"),
            (13 * day, "13 days ago"),
            (15 * day, "2 weeks ago"),
            (80 * day, "3 months ago"),
            (350 * day, "1 year ago"),
            (800 * day, "2 years ago"),
        ];
        for (seconds, text) in cases {
            assert_eq!(since(seconds), text, "{seconds}");
        }
    }

    #[test]
    fn a_clock_that_is_ahead_is_not_an_error() {
        assert_eq!(ago(i64::MAX), "just now");
        assert!(ago(0).ends_with("years ago"), "{}", ago(0));
    }
}
