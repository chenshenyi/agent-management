//! 跟 crontab 一樣的五欄：分、時、日、月、星期。

use std::collections::BTreeSet;
use std::fmt::{self, Display, Formatter};

use am_core::locale::{Msg, msg, tr};
use am_core::trf;
use jiff::civil::{Date, time};
use jiff::{Span, ZonedDateTime};

/// 一欄：名稱、最小、最大
const COLUMNS: [(Msg, i8, i8); 5] =
    [(msg("minute"), 0, 59), (msg("hour"), 0, 23), (msg("day"), 1, 31), (msg("month"), 1, 12), (msg("weekday"), 0, 7)];

const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
/// 每個月最多幾天（二月算閏年）
const LONGEST: [i8; 12] = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
/// 往後找幾天：2 月 29 日最久隔 8 年
const HORIZON: i64 = 366 * 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    /// 使用者寫的五欄
    pub fields: [String; 5],
    minutes: BTreeSet<i8>,
    hours: BTreeSet<i8>,
    days: BTreeSet<i8>,
    months: BTreeSet<i8>,
    /// 星期日是 0
    weekdays: BTreeSet<i8>,
}

/// 數字，或月份、星期的英文縮寫
fn number(text: &str, column: usize) -> Option<i8> {
    let position = |all: &[&str]| all.iter().position(|name| *name == text).and_then(|at| i8::try_from(at).ok());
    let named = match column {
        3 => position(&MONTHS).and_then(|at| at.checked_add(1)),
        4 => position(&WEEKDAYS),
        _ => None,
    };
    let digits = !text.is_empty() && text.chars().all(|one| one.is_ascii_digit());
    named.or_else(|| text.parse().ok().filter(|_| digits))
}

/// 一欄允許的值：`*`、`5`、`1-5`、`*/15`、`1,3`
fn column(text: &str, at: usize) -> Result<BTreeSet<i8>, String> {
    let Some((name, low, high)) = COLUMNS.get(at) else {
        return Ok(BTreeSet::new());
    };
    let bad = || {
        trf!(
            "Could not understand the {name} field: “{text}” ({low}–{high}, *, */5, 1-5 or 1,3)",
            name = name.tr(),
            text,
            low,
            high
        )
    };
    let mut found = BTreeSet::new();
    for part in text.split(',') {
        let (range, step) = part.split_once('/').map_or((part, None), |(range, step)| (range, Some(step)));
        let every = step.map_or(Some(1), |step| step.parse::<usize>().ok().filter(|one| *one > 0)).ok_or_else(bad)?;
        let (from, to) = match range.split_once('-') {
            _ if range == "*" => (*low, *high),
            Some((from, to)) => number(from, at).zip(number(to, at)).ok_or_else(bad)?,
            None => {
                let from = number(range, at).ok_or_else(bad)?;
                (from, if step.is_some() { *high } else { from })
            }
        };
        if from < *low || to > *high || from > to {
            return Err(bad());
        }
        // 星期日可以寫 0 或 7；`*` 走到 7 時跟 0 重複
        let last = if at == 4 && range == "*" { 6 } else { to };
        found.extend((from..=last).step_by(every).map(|value| if at == 4 && value == 7 { 0 } else { value }));
    }
    Ok(found)
}

impl Cron {
    pub fn parse(fields: [String; 5]) -> Result<Self, String> {
        let fields = fields.map(|one| one.trim().to_lowercase());
        let [minute, hour, day, month, weekday] = &fields;
        let found = Self {
            minutes: column(minute, 0)?,
            hours: column(hour, 1)?,
            days: column(day, 2)?,
            months: column(month, 3)?,
            weekdays: column(weekday, 4)?,
            fields: fields.clone(),
        };
        let first = found.days.first().copied().unwrap_or(1);
        let longest = |one: &i8| usize::try_from(*one).ok().and_then(|at| LONGEST.get(at.checked_sub(1)?)).copied();
        let possible = found.months.iter().filter_map(longest).any(|last| first <= last);
        if possible || found.any_day(4) == Some(false) {
            Ok(found)
        } else {
            Err(tr("That date does not exist, so it would never run").to_owned())
        }
    }

    /// 這一欄是不是以 `*` 開頭（沒有限制）
    fn any_day(&self, at: usize) -> Option<bool> {
        self.fields.get(at).map(|one| one.starts_with('*'))
    }

    /// 日與星期都有限制時，符合一個就算（crontab 的規則）
    fn runs_on(&self, date: Date) -> bool {
        let day = self.days.contains(&date.day());
        let weekday = self.weekdays.contains(&date.weekday().to_sunday_zero_offset());
        let either = self.any_day(2) == Some(false) && self.any_day(4) == Some(false);
        self.months.contains(&date.month()) && if either { day || weekday } else { day && weekday }
    }

    /// `after` 之後（不含）的下一次，照 `after` 的時區
    pub fn next(&self, after: &ZonedDateTime) -> Option<ZonedDateTime> {
        (0..=HORIZON).find_map(|offset| {
            let date = after.date().checked_add(Span::new().days(offset)).ok().filter(|date| self.runs_on(*date))?;
            let clocks = self.hours.iter().flat_map(|hour| self.minutes.iter().map(move |minute| (*hour, *minute)));
            clocks
                .filter_map(|(hour, minute)| {
                    let moment = date.to_datetime(time(hour, minute, 0, 0));
                    moment.to_zoned_datetime(after.time_zone().clone()).ok()
                })
                .find(|moment| moment > after)
        })
    }

    /// 一天只有一個時間、不限日期與月份時：（時、分、星期幾；空的是每天）
    pub fn simple(&self) -> Option<(i8, i8, Vec<i8>)> {
        let free = |at: usize| self.fields.get(at).is_some_and(|one| one == "*");
        let (hour, minute) = self.hours.first().zip(self.minutes.first())?;
        let single = self.hours.len() == 1 && self.minutes.len() == 1 && free(2) && free(3);
        let days = if free(4) { Vec::new() } else { self.weekdays.iter().copied().collect() };
        single.then_some((*hour, *minute, days))
    }
}

impl Display for Cron {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.fields.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use jiff::ZonedDateTime;

    use super::Cron;

    fn cron(text: &str) -> Result<Cron, String> {
        let mut parts = text.split(' ').map(str::to_owned);
        Cron::parse([(); 5].map(|()| parts.next().unwrap_or_default()))
    }

    #[test]
    fn the_next_time_follows_the_crontab_rules() {
        // 2026-12-22 是星期二；2027-03-14 02:30 在紐約不存在（日光節約時間）
        let cases = [
            ("*/15 * * * *", "2026-12-22T10:00[Asia/Taipei]", "2026-12-22T10:15[Asia/Taipei]"),
            ("5/20 9-10 * * *", "2026-12-22T09:45[Asia/Taipei]", "2026-12-22T10:05[Asia/Taipei]"),
            ("0 9 * * 1-5", "2026-12-25T09:00[Asia/Taipei]", "2026-12-28T09:00[Asia/Taipei]"),
            ("0 9 * * sun", "2026-12-22T09:00[Asia/Taipei]", "2026-12-27T09:00[Asia/Taipei]"),
            ("0 9 * * 7", "2026-12-22T09:00[Asia/Taipei]", "2026-12-27T09:00[Asia/Taipei]"),
            ("0 0 1 jan,jul *", "2026-12-22T09:00[Asia/Taipei]", "2027-01-01T00:00[Asia/Taipei]"),
            // 日與星期都給：24 日或星期五，先到的
            ("0 9 24 * 5", "2026-12-22T09:00[Asia/Taipei]", "2026-12-24T09:00[Asia/Taipei]"),
            ("0 9 24 * 5", "2026-12-24T09:00[Asia/Taipei]", "2026-12-25T09:00[Asia/Taipei]"),
            ("0 0 29 2 *", "2026-12-22T09:00[Asia/Taipei]", "2028-02-29T00:00[Asia/Taipei]"),
            ("30 2 * * *", "2027-03-14T00:00[America/New_York]", "2027-03-14T03:30[America/New_York]"),
        ];
        for (text, after, expected) in cases {
            let after: ZonedDateTime = after.parse().unwrap();
            let expected: ZonedDateTime = expected.parse().unwrap();
            assert_eq!(cron(text).unwrap().next(&after), Some(expected), "{text} after {after}");
        }
    }

    #[test]
    fn values_that_could_never_run_are_refused() {
        for bad in [
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * * 13 *",
            "* * * * 8",
            "*/0 * * * *",
            "5-1 * * * *",
            "+5 * * * *",
            "1, * * * *",
            "x * * * *",
            "0 0 31 2,4 *",
        ] {
            assert!(cron(bad).is_err(), "{bad}");
        }
        assert!(cron("0 0 31 2 1").is_ok(), "星期一照樣會跑");
    }
}
