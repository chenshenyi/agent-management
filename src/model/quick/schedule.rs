//! 快速指令的排程：`30m`、`2h`、`1d` 是每隔一段時間，`09:00` 是每天，`mon,wed 09:00` 是每週的那幾天。

use std::fmt::{self, Display, Formatter};
use std::time::Duration;

use am_core::locale::{Msg, msg, tr};
use am_core::trf;
use jiff::civil::time;
use jiff::{Span, ZonedDateTime};
use serde::{Deserialize, Serialize};

/// 命令列與檔案裡的名稱、畫面上的字，星期一在前
pub const DAYS: [(&str, Msg); 7] = [
    ("mon", msg("Mon")),
    ("tue", msg("Tue")),
    ("wed", msg("Wed")),
    ("thu", msg("Thu")),
    ("fri", msg("Fri")),
    ("sat", msg("Sat")),
    ("sun", msg("Sun")),
];

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
const LONGEST: u64 = 365 * DAY;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Schedule {
    Every {
        minutes: u64,
    },
    At {
        hour: i8,
        minute: i8,
        /// `DAYS` 的第幾個，照順序；空的是每天
        days: Vec<usize>,
    },
}

/// `90s`、`10m`、`2h`、`1d`；最長一年
pub fn parse_duration(text: &str) -> Result<Duration, String> {
    let bad = || trf!("Could not understand the length of time: {text} (e.g. 90s, 10m, 2h, 1d)", text);
    let text = text.trim();
    let unit = match text.chars().last() {
        Some('s') => 1,
        Some('m') => MINUTE,
        Some('h') => HOUR,
        Some('d') => DAY,
        Some(_) | None => return Err(bad()),
    };
    let number = text.trim_end_matches(|one: char| one.is_ascii_lowercase());
    if number.len().saturating_add(1) != text.len() {
        return Err(bad());
    }
    let seconds = number.parse::<u64>().ok().and_then(|count| count.checked_mul(unit)).ok_or_else(bad)?;
    if (1..=LONGEST).contains(&seconds) { Ok(Duration::from_secs(seconds)) } else { Err(bad()) }
}

pub fn duration_text(duration: Duration) -> String {
    let seconds = duration.as_secs();
    let whole = |unit: u64| seconds.checked_div(unit).filter(|_| seconds.is_multiple_of(unit));
    [(DAY, 'd'), (HOUR, 'h'), (MINUTE, 'm')]
        .iter()
        .find_map(|(unit, letter)| whole(*unit).map(|count| format!("{count}{letter}")))
        .unwrap_or_else(|| format!("{seconds}s"))
}

impl Schedule {
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim().to_lowercase();
        if !text.contains(':') {
            let seconds = parse_duration(&text)?.as_secs();
            return match seconds.checked_div(MINUTE) {
                Some(minutes) if minutes > 0 && seconds.is_multiple_of(MINUTE) => Ok(Self::Every { minutes }),
                Some(_) | None => Err(tr("A schedule is at least one minute, in whole minutes").to_owned()),
            };
        }
        let (days, clock) = text.rsplit_once(' ').unwrap_or(("", &text));
        let bad = || trf!("Could not understand the time: {clock} (e.g. 09:00)", clock);
        let (hour, minute) = clock.split_once(':').ok_or_else(bad)?;
        let digits = |part: &str, limit: i8| part.parse::<i8>().ok().filter(|value| (0..limit).contains(value));
        let (hour, minute) = digits(hour, 24).zip(digits(minute, 60)).ok_or_else(bad)?;
        let mut found = Vec::new();
        for name in days.split(',').map(str::trim).filter(|name| !name.is_empty()) {
            let day = DAYS.iter().position(|(known, _)| *known == name);
            found.push(day.ok_or_else(|| {
                trf!("Could not understand the day of the week: {name} (mon, tue, wed, thu, fri, sat, sun)", name)
            })?);
        }
        found.sort_unstable();
        found.dedup();
        Ok(Self::At { hour, minute, days: found })
    }

    /// 給人看的
    pub fn label(&self) -> String {
        match self {
            Self::Every { minutes } => {
                let text = duration_text(Duration::from_secs(minutes.saturating_mul(MINUTE)));
                let unit = [('d', tr(" d")), ('h', tr(" h")), ('m', tr(" min"))];
                let found =
                    unit.iter().find_map(|(letter, name)| Some(format!("{}{name}", text.strip_suffix(*letter)?)));
                trf!("Every {text}", text = found.unwrap_or(text))
            }
            Self::At { hour, minute, days } if days.is_empty() => {
                trf!("Every day at {time}", time = format!("{hour:02}:{minute:02}"))
            }
            Self::At { hour, minute, days } => {
                let names: Vec<&str> =
                    days.iter().filter_map(|day| DAYS.get(*day)).map(|(_, name)| name.tr()).collect();
                trf!("Every {names} at {time}", names = names.join(tr(", ")), time = format!("{hour:02}:{minute:02}"))
            }
        }
    }

    /// `after` 之後（不含）的下一次，照 `after` 的時區
    pub fn next(&self, after: &ZonedDateTime) -> Option<ZonedDateTime> {
        match self {
            Self::Every { minutes } => after.checked_add(Span::new().minutes(i64::try_from(*minutes).ok()?)).ok(),
            Self::At { hour, minute, days } => (0..=7_i64).find_map(|offset| {
                let date = after.date().checked_add(Span::new().days(offset)).ok()?;
                let day = usize::try_from(date.weekday().to_monday_zero_offset()).ok()?;
                let moment =
                    date.to_datetime(time(*hour, *minute, 0, 0)).to_zoned_datetime(after.time_zone().clone()).ok()?;
                Some(moment).filter(|one| one > after && (days.is_empty() || days.contains(&day)))
            }),
        }
    }
}

impl Display for Schedule {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Every { minutes } => f.write_str(&duration_text(Duration::from_secs(minutes.saturating_mul(MINUTE)))),
            Self::At { hour, minute, days } => {
                let names: Vec<&str> = days.iter().filter_map(|day| DAYS.get(*day)).map(|(name, _)| *name).collect();
                let gap = if names.is_empty() { "" } else { " " };
                write!(f, "{}{gap}{hour:02}:{minute:02}", names.join(","))
            }
        }
    }
}

impl TryFrom<String> for Schedule {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        Self::parse(&text)
    }
}

impl From<Schedule> for String {
    fn from(schedule: Schedule) -> Self {
        schedule.to_string()
    }
}

#[cfg(test)]
mod tests {
    use jiff::ZonedDateTime;

    use super::Schedule;

    #[test]
    fn text_survives_a_round_trip_and_reads_well() {
        let cases = [
            ("30m", "30m", "Every 30 min"),
            ("120m", "2h", "Every 2 h"),
            ("1d", "1d", "Every 1 d"),
            ("9:05", "09:05", "Every day at 09:05"),
            ("Fri, mon 09:00", "mon,fri 09:00", "Every Mon, Fri at 09:00"),
        ];
        for (given, written, label) in cases {
            let schedule = Schedule::parse(given).unwrap();
            assert_eq!((schedule.to_string().as_str(), schedule.label().as_str()), (written, label), "{given}");
            assert_eq!(Schedule::parse(written).unwrap(), schedule);
        }
        for bad in ["", "m", "0m", "30s", "90s", "-5m", "5mm", "5", "24:00", "12:60", "xyz 09:00", "999999999999d"] {
            assert!(Schedule::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_next_time_is_always_later() {
        // 2026-12-22 是星期二；3 月 14 日 02:30 在紐約不存在（日光節約時間）
        let cases = [
            ("90m", "2026-12-22T10:00[Asia/Taipei]", "2026-12-22T11:30[Asia/Taipei]"),
            ("09:00", "2026-12-22T08:59[Asia/Taipei]", "2026-12-22T09:00[Asia/Taipei]"),
            ("09:00", "2026-12-22T09:00[Asia/Taipei]", "2026-12-23T09:00[Asia/Taipei]"),
            ("tue 09:00", "2026-12-22T09:00[Asia/Taipei]", "2026-12-29T09:00[Asia/Taipei]"),
            ("mon,thu 09:00", "2026-12-22T09:00[Asia/Taipei]", "2026-12-24T09:00[Asia/Taipei]"),
            ("02:30", "2027-03-14T00:00[America/New_York]", "2027-03-14T03:30[America/New_York]"),
        ];
        for (schedule, after, expected) in cases {
            let after: ZonedDateTime = after.parse().unwrap();
            let expected: ZonedDateTime = expected.parse().unwrap();
            assert_eq!(Schedule::parse(schedule).unwrap().next(&after), Some(expected), "{schedule} after {after}");
        }
    }
}
