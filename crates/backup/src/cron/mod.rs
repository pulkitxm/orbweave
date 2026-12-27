use crate::civil::{DateTime, civil_from_days, days_in_month, weekday_of_days};
use crate::error::{Error, Result};
use std::fmt;
use std::str::FromStr;

const MONTH_NAMES: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const WEEKDAY_NAMES: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const SEARCH_DAYS: i64 = 366 * 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Minute,
    Hour,
    Day,
    Month,
    Weekday,
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Field::Minute => "minute",
            Field::Hour => "hour",
            Field::Day => "day of month",
            Field::Month => "month",
            Field::Weekday => "day of week",
        }
    }

    fn bounds(self) -> (u32, u32) {
        match self {
            Field::Minute => (0, 59),
            Field::Hour => (0, 23),
            Field::Day => (1, 31),
            Field::Month => (1, 12),
            Field::Weekday => (0, 7),
        }
    }

    fn names(self) -> &'static [&'static str] {
        match self {
            Field::Month => &MONTH_NAMES,
            Field::Weekday => &WEEKDAY_NAMES,
            _ => &[],
        }
    }

    fn name_base(self) -> u32 {
        if self == Field::Month { 1 } else { 0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueSet(u64);

impl ValueSet {
    pub fn contains(self, value: u32) -> bool {
        value < 64 && self.0 & (1 << value) != 0
    }

    pub fn values(self) -> Vec<u32> {
        (0..64).filter(|v| self.contains(*v)).collect()
    }

    pub fn first_at_or_after(self, from: u32) -> Option<u32> {
        (from..64).find(|v| self.contains(*v))
    }

    fn insert(&mut self, value: u32) {
        self.0 |= 1 << value;
    }

    fn full(field: Field) -> Self {
        let (lo, hi) = field.bounds();
        let hi = if field == Field::Weekday { 6 } else { hi };
        let mut set = ValueSet(0);
        for v in lo..=hi {
            set.insert(v);
        }
        set
    }

    pub fn is_full(self, field: Field) -> bool {
        self == Self::full(field)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    source: String,
    minutes: ValueSet,
    hours: ValueSet,
    days: ValueSet,
    months: ValueSet,
    weekdays: ValueSet,
    day_star: bool,
    weekday_star: bool,
}

fn parse_value(field: Field, text: &str) -> Result<u32> {
    let lower = text.to_ascii_lowercase();
    if let Some(pos) = field.names().iter().position(|n| *n == lower) {
        return Ok(pos as u32 + field.name_base());
    }
    let value: u32 = text.parse().map_err(|_| Error::Cron(format!("`{text}` is not a valid {}", field.label())))?;
    let (lo, hi) = field.bounds();
    if value < lo || value > hi {
        return Err(Error::Cron(format!("{} {value} is outside {lo}-{hi}", field.label())));
    }
    Ok(value)
}

fn parse_field(field: Field, text: &str) -> Result<ValueSet> {
    if text.is_empty() {
        return Err(Error::Cron(format!("empty {} field", field.label())));
    }
    let (lo, hi) = field.bounds();
    let mut set = ValueSet(0);
    for item in text.split(',') {
        let (range, step) = match item.split_once('/') {
            Some((r, s)) => {
                let step: u32 = s.parse().map_err(|_| Error::Cron(format!("`{s}` is not a valid step in the {} field", field.label())))?;
                if step == 0 {
                    return Err(Error::Cron(format!("step 0 in the {} field", field.label())));
                }
                (r, step)
            }
            None => (item, 1),
        };
        let (start, end) = if range == "*" {
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            let start = parse_value(field, a)?;
            let end = parse_value(field, b)?;
            if start > end {
                return Err(Error::Cron(format!("range {range} runs backwards in the {} field", field.label())));
            }
            (start, end)
        } else {
            let start = parse_value(field, range)?;
            (start, if item.contains('/') { hi } else { start })
        };
        let mut v = start;
        while v <= end {
            set.insert(if field == Field::Weekday && v == 7 { 0 } else { v });
            v = v.saturating_add(step);
        }
    }
    Ok(set)
}

fn expand_macro(expr: &str) -> Option<&'static str> {
    match expr.to_ascii_lowercase().as_str() {
        "@yearly" | "@annually" => Some("0 0 1 1 *"),
        "@monthly" => Some("0 0 1 * *"),
        "@weekly" => Some("0 0 * * 0"),
        "@daily" | "@midnight" => Some("0 0 * * *"),
        "@hourly" => Some("0 * * * *"),
        _ => None,
    }
}

impl Schedule {
    pub fn parse(expr: &str) -> Result<Self> {
        let trimmed = expr.trim();
        let expanded = if trimmed.starts_with('@') {
            expand_macro(trimmed).ok_or_else(|| Error::Cron(format!("unknown macro {trimmed}")))?
        } else {
            trimmed
        };
        let parts: Vec<&str> = expanded.split_whitespace().collect();
        if parts.len() != 5 {
            return Err(Error::Cron(format!("expected 5 fields (minute hour day month weekday), found {}", parts.len())));
        }
        Ok(Schedule {
            source: parts.join(" "),
            minutes: parse_field(Field::Minute, parts[0])?,
            hours: parse_field(Field::Hour, parts[1])?,
            days: parse_field(Field::Day, parts[2])?,
            months: parse_field(Field::Month, parts[3])?,
            weekdays: parse_field(Field::Weekday, parts[4])?,
            day_star: parts[2].starts_with('*'),
            weekday_star: parts[4].starts_with('*'),
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn set(&self, field: Field) -> ValueSet {
        match field {
            Field::Minute => self.minutes,
            Field::Hour => self.hours,
            Field::Day => self.days,
            Field::Month => self.months,
            Field::Weekday => self.weekdays,
        }
    }

    pub fn day_or_weekday(&self) -> bool {
        !self.day_star && !self.weekday_star
    }

    pub fn matches_date(&self, year: i32, month: u32, day: u32) -> bool {
        if !self.months.contains(month) || day > days_in_month(year, month) {
            return false;
        }
        let weekday = weekday_of_days(crate::civil::days_from_civil(year, month, day));
        let day_ok = self.days.contains(day);
        let weekday_ok = self.weekdays.contains(weekday);
        if self.day_or_weekday() { day_ok || weekday_ok } else { day_ok && weekday_ok }
    }

    pub fn matches(&self, at: &DateTime) -> bool {
        self.minutes.contains(at.minute) && self.hours.contains(at.hour) && self.matches_date(at.year, at.month, at.day)
    }

    fn first_time_from(&self, hour: u32, minute: u32) -> Option<(u32, u32)> {
        let mut h = self.hours.first_at_or_after(hour)?;
        let mut from_minute = if h == hour { minute } else { 0 };
        loop {
            if h > 23 {
                return None;
            }
            if let Some(m) = self.minutes.first_at_or_after(from_minute).filter(|m| *m < 60) {
                return Some((h, m));
            }
            h = self.hours.first_at_or_after(h + 1)?;
            from_minute = 0;
        }
    }

    pub fn next_after(&self, after: &DateTime) -> Option<DateTime> {
        let start = DateTime::from_unix(after.to_unix() - i64::from(after.second) + 60);
        let first_day = start.days();
        for offset in 0..SEARCH_DAYS {
            let days = first_day + offset;
            let (year, month, day) = civil_from_days(days);
            if !self.matches_date(year, month, day) {
                continue;
            }
            let (from_hour, from_minute) = if offset == 0 { (start.hour, start.minute) } else { (0, 0) };
            if let Some((hour, minute)) = self.first_time_from(from_hour, from_minute) {
                return Some(DateTime { year, month, day, hour, minute, second: 0 });
            }
        }
        None
    }

    pub fn next_after_with_offset(&self, now_secs: i64, offset_at: impl Fn(i64) -> i32) -> Option<i64> {
        let mut local_now = now_secs + i64::from(offset_at(now_secs));
        for _ in 0..4 {
            let next_local = self.next_after(&DateTime::from_unix(local_now))?.to_unix();
            let guess = next_local - i64::from(offset_at(now_secs));
            let utc = next_local - i64::from(offset_at(guess));
            if utc > now_secs {
                return Some(utc);
            }
            local_now = next_local;
        }
        None
    }

    pub fn next_run_ms(&self, now_ms: i64) -> Option<i64> {
        let now_secs = now_ms.div_euclid(1000);
        self.next_after_with_offset(now_secs, orbweave_sys::tz::local_offset_secs).map(|s| s * 1000)
    }
}

impl FromStr for Schedule {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        Schedule::parse(s)
    }
}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime {
        DateTime { year, month, day, hour, minute, second: 0 }
    }

    fn next(expr: &str, from: DateTime) -> DateTime {
        Schedule::parse(expr).unwrap().next_after(&from).unwrap()
    }

    #[test]
    fn parses_lists_ranges_steps_and_names() {
        let s = Schedule::parse("*/15 9-17/4 1,15 JAN-mar mon-fri").unwrap();
        assert_eq!(s.set(Field::Minute).values(), vec![0, 15, 30, 45]);
        assert_eq!(s.set(Field::Hour).values(), vec![9, 13, 17]);
        assert_eq!(s.set(Field::Day).values(), vec![1, 15]);
        assert_eq!(s.set(Field::Month).values(), vec![1, 2, 3]);
        assert_eq!(s.set(Field::Weekday).values(), vec![1, 2, 3, 4, 5]);
        assert_eq!(s.to_string(), "*/15 9-17/4 1,15 JAN-mar mon-fri");
    }

    #[test]
    fn weekday_seven_is_sunday_and_start_step_runs_to_max() {
        let s = Schedule::parse("5/20 0 * * 5-7").unwrap();
        assert_eq!(s.set(Field::Minute).values(), vec![5, 25, 45]);
        assert_eq!(s.set(Field::Weekday).values(), vec![0, 5, 6]);
        assert_eq!(Schedule::parse("0 0 * * 7").unwrap().set(Field::Weekday).values(), vec![0]);
    }

    #[test]
    fn macros_expand() {
        assert_eq!(Schedule::parse("@daily").unwrap().source(), "0 0 * * *");
        assert_eq!(Schedule::parse("@hourly").unwrap().source(), "0 * * * *");
        assert!(Schedule::parse("@sometimes").is_err());
    }

    #[test]
    fn rejects_malformed_expressions() {
        for bad in [
            "",
            "* * * *",
            "* * * * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * * 13 *",
            "* * * * 8",
            "*/0 * * * *",
            "5-1 * * * *",
            "a * * * *",
            "* * * foo *",
            "1,,2 * * * *",
        ] {
            assert!(Schedule::parse(bad).is_err(), "{bad:?} should fail");
        }
    }

    #[test]
    fn next_is_strictly_after_and_minute_aligned() {
        let from = DateTime { year: 2026, month: 12, day: 24, hour: 10, minute: 15, second: 30 };
        assert_eq!(next("* * * * *", from), at(2026, 12, 24, 10, 16));
        assert_eq!(next("15 10 * * *", at(2026, 12, 24, 10, 15)), at(2026, 12, 25, 10, 15));
        assert_eq!(next("*/10 * * * *", at(2026, 12, 24, 10, 15)), at(2026, 12, 24, 10, 20));
    }

    #[test]
    fn rolls_over_hours_days_months_and_years() {
        assert_eq!(next("0 * * * *", at(2026, 12, 31, 23, 30)), at(2027, 1, 1, 0, 0));
        assert_eq!(next("30 2 1 * *", at(2026, 1, 31, 12, 0)), at(2026, 2, 1, 2, 30));
        assert_eq!(next("0 0 1 1 *", at(2026, 6, 1, 0, 0)), at(2027, 1, 1, 0, 0));
        assert_eq!(next("59 23 31 12 *", at(2026, 12, 31, 23, 59)), at(2027, 12, 31, 23, 59));
    }

    #[test]
    fn skips_months_without_the_day() {
        assert_eq!(next("0 0 31 * *", at(2026, 4, 1, 0, 0)), at(2026, 5, 31, 0, 0));
        assert_eq!(next("0 0 30 * *", at(2026, 1, 31, 0, 0)), at(2026, 3, 30, 0, 0));
    }

    #[test]
    fn leap_day_waits_for_leap_years_and_skips_2100() {
        assert_eq!(next("0 0 29 2 *", at(2026, 3, 1, 0, 0)), at(2028, 2, 29, 0, 0));
        assert_eq!(next("0 0 29 2 *", at(2096, 3, 1, 0, 0)), at(2104, 2, 29, 0, 0));
    }

    #[test]
    fn impossible_dates_never_run() {
        assert!(Schedule::parse("0 0 30 2 *").unwrap().next_after(&at(2026, 1, 1, 0, 0)).is_none());
        assert!(Schedule::parse("0 0 31 4,6,9,11 *").unwrap().next_after(&at(2026, 1, 1, 0, 0)).is_none());
    }

    #[test]
    fn day_and_weekday_restricted_means_either() {
        let s = Schedule::parse("0 9 13 * fri").unwrap();
        assert!(s.day_or_weekday());
        assert_eq!(s.next_after(&at(2026, 12, 24, 10, 0)).unwrap(), at(2026, 12, 25, 9, 0));
        assert_eq!(s.next_after(&at(2027, 1, 12, 10, 0)).unwrap(), at(2027, 1, 13, 9, 0));
    }

    #[test]
    fn starred_day_with_step_means_both() {
        let s = Schedule::parse("0 9 */2 * mon").unwrap();
        assert!(!s.day_or_weekday());
        let found = s.next_after(&at(2026, 12, 24, 0, 0)).unwrap();
        assert_eq!(found.weekday(), 1);
        assert_eq!(found.day % 2, 1);
        assert_eq!(found, at(2027, 1, 11, 9, 0));
    }

    #[test]
    fn weekday_names_and_sunday() {
        assert_eq!(next("0 12 * * sun", at(2026, 12, 24, 0, 0)), at(2026, 12, 27, 12, 0));
        assert_eq!(next("0 12 * * 7", at(2026, 12, 24, 0, 0)), at(2026, 12, 27, 12, 0));
    }

    #[test]
    fn offsets_are_applied_around_local_time() {
        let s = Schedule::parse("0 9 * * *").unwrap();
        let now = at(2026, 12, 24, 0, 0).to_unix();
        let utc = s.next_after_with_offset(now, |_| 5 * 3600 + 1800).unwrap();
        assert_eq!(DateTime::from_unix(utc), at(2026, 12, 24, 3, 30));
        let utc = s.next_after_with_offset(now, |_| -8 * 3600).unwrap();
        assert_eq!(DateTime::from_unix(utc), at(2026, 12, 24, 17, 0));
    }

    #[test]
    fn next_run_ms_uses_the_os_offset() {
        let s = Schedule::parse("* * * * *").unwrap();
        let now = orbweave_sys::now_ms();
        let next = s.next_run_ms(now).unwrap();
        assert!(next > now && next - now <= 60_000 + 1000);
        assert_eq!(next % 1000, 0);
    }
}
