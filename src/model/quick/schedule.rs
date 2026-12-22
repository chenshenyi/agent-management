//! 快速指令的排程：五欄的 cron（`0 9 * * 1-5`），或每隔一段時間（`90m`、`2h`）。
//! `09:00`、`mon,wed 09:00` 是 cron 的簡寫，存成五欄。

use std::collections::BTreeSet;
use std::fmt::{self, Display, Formatter};
use std::time::Duration;

use am_core::locale::{Msg, msg, tr};
use am_core::trf;
use jiff::{Span, ZonedDateTime};
use serde::{Deserialize, Serialize};

use super::cron::Cron;

/// 星期的簡寫、cron 的數字與畫面上的字，星期一在前
const DAYS: [(&str, i8, Msg); 7] = [
    ("mon", 1, msg("Mon")),
    ("tue", 2, msg("Tue")),
    ("wed", 3, msg("Wed")),
    ("thu", 4, msg("Thu")),
    ("fri", 5, msg("Fri")),
    ("sat", 6, msg("Sat")),
    ("sun", 0, msg("Sun")),
];

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
const LONGEST: u64 = 365 * DAY;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Schedule {
    /// 每隔一段時間，從上一次往後算；只能用命令列設，表單用 cron
    Every {
        minutes: u64,
    },
    Cron(Box<Cron>),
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

/// `09:00`、`mon,fri 09:00` 寫成 cron
fn at(text: &str) -> Result<Schedule, String> {
    let (days, clock) = text.rsplit_once(' ').unwrap_or(("", text));
    let bad = || trf!("Could not understand the time: {clock} (e.g. 09:00)", clock);
    let (hour, minute) = clock.split_once(':').ok_or_else(bad)?;
    let digits = |part: &str, limit: i8| part.parse::<i8>().ok().filter(|value| (0..limit).contains(value));
    let (hour, minute) = digits(hour, 24).zip(digits(minute, 60)).ok_or_else(bad)?;
    let mut found = BTreeSet::new();
    for name in days.split(',').map(str::trim).filter(|name| !name.is_empty()) {
        let day = DAYS.iter().find(|(known, ..)| *known == name).map(|(_, number, _)| *number);
        found.insert(day.ok_or_else(|| {
            trf!("Could not understand the day of the week: {name} (mon, tue, wed, thu, fri, sat, sun)", name)
        })?);
    }
    let numbers: Vec<String> = found.iter().map(ToString::to_string).collect();
    let weekdays = if numbers.is_empty() { "*".to_owned() } else { numbers.join(",") };
    let any = || "*".to_owned();
    Cron::parse([minute.to_string(), hour.to_string(), any(), any(), weekdays]).map(|one| Schedule::Cron(Box::new(one)))
}

impl Schedule {
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim().to_lowercase();
        let parts: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
        if let Ok(fields) = <[String; 5]>::try_from(parts) {
            return Cron::parse(fields).map(|one| Self::Cron(Box::new(one)));
        }
        if text.contains(':') {
            return at(&text);
        }
        let seconds = parse_duration(&text)?.as_secs();
        match seconds.checked_div(MINUTE) {
            Some(minutes) if minutes > 0 && seconds.is_multiple_of(MINUTE) => Ok(Self::Every { minutes }),
            Some(_) | None => Err(tr("A schedule is at least one minute, in whole minutes").to_owned()),
        }
    }

    /// 給人看的；不是每天或每週的固定時間就照原樣寫五欄
    pub fn label(&self) -> String {
        let cron = match self {
            Self::Every { minutes } => {
                let text = duration_text(Duration::from_secs(minutes.saturating_mul(MINUTE)));
                let unit = [('d', tr(" d")), ('h', tr(" h")), ('m', tr(" min"))];
                let found =
                    unit.iter().find_map(|(letter, name)| Some(format!("{}{name}", text.strip_suffix(*letter)?)));
                return trf!("Every {text}", text = found.unwrap_or(text));
            }
            Self::Cron(cron) => cron,
        };
        let Some((hour, minute, days)) = cron.simple() else {
            return cron.to_string();
        };
        let time = format!("{hour:02}:{minute:02}");
        if days.is_empty() {
            return trf!("Every day at {time}", time);
        }
        let names: Vec<&str> =
            DAYS.iter().filter(|(_, number, _)| days.contains(number)).map(|(.., name)| name.tr()).collect();
        trf!("Every {names} at {time}", names = names.join(tr(", ")), time)
    }

    /// `after` 之後（不含）的下一次，照 `after` 的時區
    pub fn next(&self, after: &ZonedDateTime) -> Option<ZonedDateTime> {
        match self {
            Self::Every { minutes } => after.checked_add(Span::new().minutes(i64::try_from(*minutes).ok()?)).ok(),
            Self::Cron(cron) => cron.next(after),
        }
    }
}

impl Display for Schedule {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Every { minutes } => f.write_str(&duration_text(Duration::from_secs(minutes.saturating_mul(MINUTE)))),
            Self::Cron(cron) => cron.fmt(f),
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
            ("9:05", "5 9 * * *", "Every day at 09:05"),
            ("Fri, mon 09:00", "0 9 * * 1,5", "Every Mon, Fri at 09:00"),
            ("sun,mon 09:00", "0 9 * * 0,1", "Every Mon, Sun at 09:00"),
            ("*/15  9-17 * * MON-fri", "*/15 9-17 * * mon-fri", "*/15 9-17 * * mon-fri"),
        ];
        for (given, written, label) in cases {
            let schedule = Schedule::parse(given).unwrap();
            assert_eq!((schedule.to_string().as_str(), schedule.label().as_str()), (written, label), "{given}");
            assert_eq!(Schedule::parse(written).unwrap(), schedule);
        }
        for bad in
            ["", "m", "0m", "30s", "90s", "-5m", "5mm", "5", "24:00", "12:60", "xyz 09:00", "* * * *", "999999999999d"]
        {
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
