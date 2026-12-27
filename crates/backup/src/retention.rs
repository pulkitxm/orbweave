use crate::bundle::EXTENSION;
use crate::civil::DateTime;

pub const NAME_PREFIX: &str = "orbweave-";

pub fn bundle_file_name(created_ms: i64) -> String {
    let dt = DateTime::from_unix(created_ms.div_euclid(1000));
    let millis = created_ms.rem_euclid(1000);
    format!(
        "{NAME_PREFIX}{:04}{:02}{:02}T{:02}{:02}{:02}.{millis:03}Z.{EXTENSION}",
        dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second
    )
}

fn digits(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

pub fn parse_bundle_time(name: &str) -> Option<i64> {
    let rest = name.strip_prefix(NAME_PREFIX)?;
    let stamp = rest.strip_suffix(&format!(".{EXTENSION}")).unwrap_or(rest).strip_suffix('Z')?;
    let (main, millis) = stamp.split_once('.')?;
    let (date, time) = main.split_once('T')?;
    if date.len() != 8 || time.len() != 6 || millis.len() != 3 {
        return None;
    }
    let dt = DateTime {
        year: digits(date.get(..4)?)? as i32,
        month: digits(date.get(4..6)?)?,
        day: digits(date.get(6..)?)?,
        hour: digits(time.get(..2)?)?,
        minute: digits(time.get(2..4)?)?,
        second: digits(time.get(4..)?)?,
    };
    if !dt.is_valid() {
        return None;
    }
    Some(dt.to_unix() * 1000 + i64::from(digits(millis)?))
}

pub const DAY_MS: i64 = 86_400_000;
pub const DAILY: i64 = 7;
pub const WEEKLY: i64 = 4;
pub const MONTHLY: i64 = 6;

fn day(ms: i64) -> i64 {
    ms.div_euclid(DAY_MS)
}

fn week(ms: i64) -> i64 {
    (day(ms) + 3).div_euclid(7)
}

fn month(ms: i64) -> i64 {
    let dt = DateTime::from_unix(ms.div_euclid(1000));
    i64::from(dt.year) * 12 + i64::from(dt.month)
}

fn keep_one_per(dated: &[(i64, &String)], kept: &mut [bool], span: i64, bucket: fn(i64) -> i64) {
    let Some(newest) = dated.first().map(|(time, _)| bucket(*time)) else {
        return;
    };
    let mut seen = Vec::new();
    for (index, (time, _)) in dated.iter().enumerate() {
        let current = bucket(*time);
        if newest - current >= span {
            break;
        }
        if !seen.contains(&current) {
            seen.push(current);
            kept[index] = true;
        }
    }
}

pub fn from_the_future(created_ms: i64, now_ms: i64) -> bool {
    created_ms > now_ms.saturating_add(DAY_MS)
}

pub fn select_expired(names: &[String], keep: usize, now_ms: i64) -> Vec<String> {
    let mut dated: Vec<(i64, &String)> = names.iter().filter_map(|n| parse_bundle_time(n).map(|t| (t, n))).collect();
    dated.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(a.1)));
    let (ahead, past): (Vec<_>, Vec<_>) = dated.into_iter().partition(|(time, _)| from_the_future(*time, now_ms));
    [past, ahead].into_iter().flat_map(|group| thin_out(group, keep.max(1))).collect()
}

fn thin_out(dated: Vec<(i64, &String)>, keep: usize) -> Vec<String> {
    let mut kept = vec![false; dated.len()];
    kept.iter_mut().take(keep).for_each(|slot| *slot = true);
    keep_one_per(&dated, &mut kept, DAILY, day);
    keep_one_per(&dated, &mut kept, WEEKLY, week);
    keep_one_per(&dated, &mut kept, MONTHLY, month);
    dated.into_iter().zip(kept).filter(|(_, kept)| !kept).map(|((_, name), _)| name.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_sort_lexically() {
        let ms = 1_798_118_130_042;
        let name = bundle_file_name(ms);
        assert_eq!(name, "orbweave-20261224T131530.042Z.owbk");
        assert_eq!(parse_bundle_time(&name), Some(ms));
        assert_eq!(parse_bundle_time("orbweave-20261224T131530.042Z"), Some(ms));
        assert!(bundle_file_name(ms) < bundle_file_name(ms + 1));
    }

    #[test]
    fn foreign_names_are_ignored() {
        for bad in [
            "notes.txt",
            "orbweave-2026.owbk",
            "orbweave-20261340T131530.042Z.owbk",
            "orbweave-20261224T131530Z.owbk",
            "orbweave-2026122xT131530.042Z.owbk",
        ] {
            assert_eq!(parse_bundle_time(bad), None, "{bad}");
        }
    }

    const HOUR_MS: i64 = 3_600_000;

    #[test]
    fn keeps_newest_n() {
        let names: Vec<String> = [5, 1, 4, 2, 3].iter().map(|h| bundle_file_name(h * HOUR_MS)).chain(["readme.md".to_string()]).collect();
        let expired = select_expired(&names, 3, DAY_MS);
        assert_eq!(expired, vec![bundle_file_name(2 * HOUR_MS), bundle_file_name(HOUR_MS)]);
        assert!(select_expired(&names, 10, DAY_MS).is_empty());
        assert_eq!(select_expired(&names, 0, DAY_MS).len(), 4);
    }

    #[test]
    fn a_clock_set_back_for_a_day_does_not_expire_the_older_months() {
        let newest = 1_798_118_130_042;
        let months: Vec<String> = (0..6).map(|month| bundle_file_name(newest - month * 30 * DAY_MS)).collect();
        let kept_before = select_expired(&months, 1, newest).is_empty();
        let mut names = months.clone();
        names.push(bundle_file_name(5 * DAY_MS));
        let expired = select_expired(&names, 1, 5 * DAY_MS);
        assert!(kept_before && expired.is_empty(), "{expired:?}");
    }

    #[test]
    fn keeps_one_per_day_week_and_month_besides_the_newest() {
        let newest = 1_798_118_130_042;
        let mut names: Vec<String> = (0..400).map(|d| bundle_file_name(newest - d * DAY_MS)).collect();
        names.extend((1..5).map(|h| bundle_file_name(newest - h * HOUR_MS)));
        let expired = select_expired(&names, 3, newest);
        let kept: Vec<&String> = names.iter().filter(|name| !expired.contains(name)).collect();
        let days: Vec<i64> = kept.iter().filter_map(|name| parse_bundle_time(name)).map(|t| (newest - t) / DAY_MS).collect();
        for recent in 0..7 {
            assert!(days.contains(&recent), "day {recent} is kept: {days:?}");
        }
        assert!(!days.contains(&40), "{days:?}");
        assert!(days.iter().any(|d| (140..=185).contains(d)), "a bundle from about six months ago is kept: {days:?}");
        assert!(!days.iter().any(|d| *d > 200), "{days:?}");
        assert!(kept.len() < 3 + 7 + 4 + 6, "{}", kept.len());
        assert!(kept.contains(&&bundle_file_name(newest)));
    }
}
