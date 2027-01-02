//! 月曆的日期：讀、往前往後走、一個月排成六個禮拜。

use jiff::civil::{Date, Weekday};
use jiff::{Span, ZonedDateTime};

pub(super) fn today() -> Date {
    ZonedDateTime::now().date()
}

/// 只認 `YYYY-MM-DD`
pub(super) fn read(text: &str) -> Option<Date> {
    let text = text.trim();
    text.parse().ok().filter(|date: &Date| date.to_string() == text)
}

/// 往後幾天、幾個月（負的是往前）；看不懂的從今天算，超出範圍的不動
pub(super) fn step(from: &str, days: i32, months: i32) -> String {
    let start = read(from).unwrap_or_else(today);
    let moved =
        Span::new().try_days(days).and_then(|span| span.try_months(months)).and_then(|span| start.checked_add(span));
    moved.unwrap_or(start).to_string()
}

/// `at` 那個月的六個禮拜，從 `first` 那一天開始排
pub(super) fn weeks(at: Date, first: Weekday) -> impl Iterator<Item = Date> {
    let begin = at.first_of_month();
    let before = i64::from(begin.weekday().since(first));
    (0..42_i64).filter_map(move |index| begin.checked_add(Span::new().days(index.saturating_sub(before))).ok())
}

#[cfg(test)]
mod tests {
    use jiff::civil::{Weekday, date};

    use super::{read, step, today, weeks};

    #[test]
    fn a_month_is_six_weeks_from_the_first_day_of_the_week() {
        // 2027-01-01 是星期五
        let sunday: Vec<_> = weeks(date(2027, 1, 15), Weekday::Sunday).collect();
        assert_eq!((sunday.len(), sunday[0], sunday[41]), (42, date(2026, 12, 27), date(2027, 2, 6)));
        assert_eq!(weeks(date(2027, 1, 1), Weekday::Monday).next(), Some(date(2026, 12, 28)));
        assert_eq!(weeks(date(2027, 1, 1), Weekday::Friday).next(), Some(date(2027, 1, 1)));
    }

    #[test]
    fn only_one_way_of_writing_a_date_is_read() {
        assert_eq!(read(" 2027-02-28 "), Some(date(2027, 2, 28)));
        for odd in ["", "2027-02-30", "2027-2-3", "20270203", "tomorrow", "2027-02-03T10:00"] {
            assert_eq!(read(odd), None, "{odd}");
        }
    }

    #[test]
    fn steps_stay_inside_the_month_they_land_in() {
        assert_eq!(step("2027-01-31", 0, 1), "2027-02-28");
        assert_eq!(step("2027-01-01", -1, 0), "2026-12-31");
        assert_eq!(step("nothing", 0, 0), today().to_string());
        assert_eq!(step("9999-12-31", 1, 0), "9999-12-31");
    }
}
