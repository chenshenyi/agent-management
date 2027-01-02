//! 月份與星期的名稱、一週從哪一天開始：問系統，不必自己翻譯。

use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use objc2::rc::Retained;
use objc2_foundation::{NSCalendar, NSDate, NSDateFormatter, NSLocale, NSString};

/// 照介面的語言（`am_core::locale::code`）
fn formatter(language: &str) -> Retained<NSDateFormatter> {
    #[expect(unsafe_code, reason = "系統的日期格式沒有安全的介面")]
    // SAFETY: 都是一般物件，只在這個函式與呼叫它的人手上
    unsafe {
        let found = NSDateFormatter::new();
        found.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(&NSString::from_str(language))));
        found
    }
}

/// 「January 2027」，年月的順序照語言
pub(super) fn month(at: Date, language: &str) -> String {
    let noon = at.first_of_month().at(12, 0, 0, 0).to_zoned_datetime(TimeZone::system());
    let seconds = noon.map_or_default(|time| time.timestamp().as_second());
    #[expect(clippy::cast_precision_loss, clippy::as_conversions, reason = "離現在幾千年內的秒數都準")]
    let seconds = seconds as f64;
    let shape = formatter(language);
    #[expect(unsafe_code, reason = "系統的日期格式沒有安全的介面")]
    // SAFETY: 同上；範本是固定的字串
    unsafe {
        shape.setLocalizedDateFormatFromTemplate(&NSString::from_str("yMMMM"));
        shape.stringFromDate(&NSDate::dateWithTimeIntervalSince1970(seconds)).to_string()
    }
}

/// 一週七天最短的寫法，從 `first` 開始
pub(super) fn weekdays(first: Weekday, language: &str) -> Vec<String> {
    #[expect(unsafe_code, reason = "系統的日期格式沒有安全的介面")]
    // SAFETY: 同上；回傳的是七個字串的陣列，從星期日開始
    let names = unsafe { formatter(language).veryShortStandaloneWeekdaySymbols() };
    let mut names: Vec<String> = names.iter().map(ToString::to_string).collect();
    let at = usize::try_from(first.to_sunday_zero_offset()).unwrap_or_default();
    if at < names.len() {
        names.rotate_left(at);
    }
    names
}

/// 使用者在系統設定選的
pub(super) fn first_weekday() -> Weekday {
    #[expect(unsafe_code, reason = "系統的月曆沒有安全的介面")]
    // SAFETY: 只讀一個數字，星期日是 1
    let first = unsafe { NSCalendar::currentCalendar().firstWeekday() };
    i8::try_from(first).ok().and_then(|day| Weekday::from_sunday_one_offset(day).ok()).unwrap_or(Weekday::Sunday)
}

#[cfg(test)]
mod tests {
    use jiff::civil::{Weekday, date};

    use super::{first_weekday, month, weekdays};

    #[test]
    fn the_system_names_months_and_days() {
        assert_eq!(month(date(2027, 1, 31), "en"), "January 2027");
        assert!(month(date(2027, 1, 1), "zh-Hant").starts_with("2027"));
        assert_eq!(weekdays(Weekday::Sunday, "en"), ["S", "M", "T", "W", "T", "F", "S"]);
        assert_eq!(weekdays(Weekday::Monday, "en").last().map(String::as_str), Some("S"));
        assert_eq!(weekdays(first_weekday(), "ja").len(), 7);
    }
}
