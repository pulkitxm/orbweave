pub const SECOND_MS: i64 = 1_000;
pub const MINUTE_MS: i64 = 60 * SECOND_MS;
pub const HOUR_MS: i64 = 60 * MINUTE_MS;
pub const FIRST_DELAY_MS: i64 = MINUTE_MS;
pub const FIRST_SPREAD_MS: i64 = MINUTE_MS;
pub const INTERVAL_MS: i64 = 5 * HOUR_MS;
pub const BACKOFF_BASE_MS: i64 = 15 * MINUTE_MS;
pub const BACKOFF_MAX_MS: i64 = 5 * HOUR_MS;
pub const RETRY_AFTER_CAP_SECS: u64 = 86_400;
pub const LONGEST_WAIT_MS: i64 = RETRY_AFTER_CAP_SECS as i64 * SECOND_MS;

pub trait Random {
    fn below(&mut self, bound: u64) -> u64;
}

pub struct OsRandom;

impl Random for OsRandom {
    fn below(&mut self, bound: u64) -> u64 {
        orbweave_sys::random::random_below(bound)
    }
}

pub fn jitter(wait_ms: i64, random: &mut dyn Random) -> i64 {
    let permille = 900 + random.below(201) as i64;
    wait_ms.saturating_mul(permille) / 1000
}

pub fn backoff_ms(failures: u32) -> i64 {
    if failures == 0 {
        return 0;
    }
    let shift = (failures - 1).min(20);
    BACKOFF_BASE_MS.saturating_mul(1i64 << shift).min(BACKOFF_MAX_MS)
}

pub fn first_check_at(launch_ms: i64, last_success_ms: Option<i64>, random: &mut dyn Random) -> i64 {
    let warmup = launch_ms + FIRST_DELAY_MS + random.below(FIRST_SPREAD_MS as u64 + 1) as i64;
    match last_success_ms.filter(|last| *last <= launch_ms) {
        Some(last) => warmup.max(last + jitter(INTERVAL_MS, random)),
        None => warmup,
    }
}

pub fn is_due(next_ms: i64, now_ms: i64) -> bool {
    next_ms <= now_ms || next_ms - now_ms > LONGEST_WAIT_MS
}

pub fn after_success(now_ms: i64, random: &mut dyn Random) -> i64 {
    now_ms + jitter(INTERVAL_MS, random)
}

pub fn after_failure(now_ms: i64, failures: u32, retry_after_secs: Option<u64>, random: &mut dyn Random) -> i64 {
    let backoff = jitter(backoff_ms(failures.max(1)), random);
    let server = retry_after_secs.map_or(0, |secs| secs.min(RETRY_AFTER_CAP_SECS) as i64 * SECOND_MS);
    now_ms + backoff.max(server)
}

pub fn retry_after_secs(value: &str, now_secs: i64) -> Option<u64> {
    let value = value.trim();
    if let Ok(secs) = value.parse::<u64>() {
        return Some(secs);
    }
    let at = parse_http_date(value)?;
    Some((at - now_secs).max(0) as u64)
}

fn parse_http_date(value: &str) -> Option<i64> {
    let parts: Vec<&str> = value.split_whitespace().collect();
    let [_, day, month, year, time, zone] = parts[..] else { return None };
    if zone != "GMT" {
        return None;
    }
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| *m == month)? + 1;
    let text = format!("{year:0>4}-{month:02}-{day:0>2}T{time}Z");
    crate::time::Timestamp::parse(&text).map(|t| t.secs())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub struct Fixed(pub u64);

    impl Random for Fixed {
        fn below(&mut self, bound: u64) -> u64 {
            self.0.min(bound - 1)
        }
    }

    #[test]
    fn jitter_stays_within_ten_percent() {
        assert_eq!(jitter(INTERVAL_MS, &mut Fixed(0)), INTERVAL_MS * 9 / 10);
        assert_eq!(jitter(INTERVAL_MS, &mut Fixed(u64::MAX)), INTERVAL_MS * 11 / 10);
        assert_eq!(jitter(INTERVAL_MS, &mut Fixed(100)), INTERVAL_MS);
        let mut os = OsRandom;
        for _ in 0..2000 {
            let wait = jitter(INTERVAL_MS, &mut os);
            assert!((INTERVAL_MS * 9 / 10..=INTERVAL_MS * 11 / 10).contains(&wait), "{wait}");
        }
    }

    #[test]
    fn backoff_doubles_from_fifteen_minutes_up_to_five_hours() {
        assert_eq!(backoff_ms(1), 15 * MINUTE_MS);
        assert_eq!(backoff_ms(2), 30 * MINUTE_MS);
        assert_eq!(backoff_ms(3), 60 * MINUTE_MS);
        assert_eq!(backoff_ms(5), 4 * HOUR_MS);
        assert_eq!(backoff_ms(6), 5 * HOUR_MS);
        assert_eq!(backoff_ms(60), 5 * HOUR_MS);
        assert_eq!(backoff_ms(u32::MAX), 5 * HOUR_MS);
        for failures in 1..40 {
            assert!(backoff_ms(failures) <= BACKOFF_MAX_MS);
            assert!(backoff_ms(failures + 1) >= backoff_ms(failures));
        }
    }

    #[test]
    fn first_check_waits_one_to_two_minutes_after_launch() {
        assert_eq!(first_check_at(1_000, None, &mut Fixed(0)), 1_000 + MINUTE_MS);
        assert_eq!(first_check_at(1_000, None, &mut Fixed(u64::MAX)), 1_000 + 2 * MINUTE_MS);
        let mut os = OsRandom;
        for _ in 0..500 {
            let at = first_check_at(0, None, &mut os);
            assert!((MINUTE_MS..=2 * MINUTE_MS).contains(&at));
        }
    }

    #[test]
    fn first_check_respects_a_recent_success() {
        let launch = 10 * HOUR_MS;
        let recent = launch - HOUR_MS;
        let at = first_check_at(launch, Some(recent), &mut Fixed(100));
        assert_eq!(at, recent + INTERVAL_MS);
        let long_ago = launch - 10 * HOUR_MS;
        assert!(first_check_at(launch, Some(long_ago), &mut Fixed(100)) <= launch + 2 * MINUTE_MS);
    }

    #[test]
    fn failures_honour_retry_after_with_a_one_day_cap() {
        let now = 0;
        assert_eq!(after_failure(now, 1, None, &mut Fixed(100)), 15 * MINUTE_MS);
        assert_eq!(after_failure(now, 1, Some(3600), &mut Fixed(100)), HOUR_MS);
        assert_eq!(after_failure(now, 1, Some(60), &mut Fixed(100)), 15 * MINUTE_MS);
        assert_eq!(after_failure(now, 1, Some(10 * 86_400), &mut Fixed(100)), 86_400 * SECOND_MS);
        assert_eq!(after_failure(now, 0, None, &mut Fixed(100)), 15 * MINUTE_MS);
        let mut os = OsRandom;
        for failures in 1..12 {
            let at = after_failure(now, failures, None, &mut os);
            assert!(at >= backoff_ms(failures) * 9 / 10 && at <= backoff_ms(failures) * 11 / 10);
        }
    }

    #[test]
    fn success_schedules_the_next_interval() {
        assert_eq!(after_success(5, &mut Fixed(0)), 5 + INTERVAL_MS * 9 / 10);
    }

    #[test]
    fn retry_after_accepts_seconds_and_http_dates() {
        assert_eq!(retry_after_secs("120", 0), Some(120));
        let now = crate::time::Timestamp::parse("2026-12-24T10:00:00Z").unwrap().secs();
        assert_eq!(retry_after_secs("Thu, 24 Dec 2026 10:01:00 GMT", now), Some(60));
        assert_eq!(retry_after_secs("Thu, 24 Dec 2026 09:00:00 GMT", now), Some(0));
        assert_eq!(retry_after_secs("soon", now), None);
    }

    #[test]
    fn a_clock_that_was_wrong_never_stops_the_checks() {
        let now = 1_000 * HOUR_MS;
        let year = 365 * 24 * HOUR_MS;
        assert_eq!(first_check_at(now, Some(now + year), &mut Fixed(0)), now + FIRST_DELAY_MS);
        assert!(is_due(now, now));
        assert!(!is_due(now + INTERVAL_MS, now));
        assert!(!is_due(now + LONGEST_WAIT_MS, now));
        assert!(is_due(now + year, now));
    }
}
