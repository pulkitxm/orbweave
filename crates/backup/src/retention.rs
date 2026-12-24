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
        year: digits(&date[..4])? as i32,
        month: digits(&date[4..6])?,
        day: digits(&date[6..])?,
        hour: digits(&time[..2])?,
        minute: digits(&time[2..4])?,
        second: digits(&time[4..])?,
    };
    if !dt.is_valid() {
        return None;
    }
    Some(dt.to_unix() * 1000 + i64::from(digits(millis)?))
}

pub fn select_expired(names: &[String], keep: usize) -> Vec<String> {
    let keep = keep.max(1);
    let mut dated: Vec<(i64, &String)> = names.iter().filter_map(|n| parse_bundle_time(n).map(|t| (t, n))).collect();
    dated.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(a.1)));
    dated.into_iter().skip(keep).map(|(_, n)| n.clone()).collect()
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

    #[test]
    fn keeps_newest_n() {
        let names: Vec<String> =
            [5, 1, 4, 2, 3].iter().map(|d| bundle_file_name(d * 86_400_000)).chain(["readme.md".to_string()]).collect();
        let expired = select_expired(&names, 3);
        assert_eq!(expired, vec![bundle_file_name(2 * 86_400_000), bundle_file_name(86_400_000)]);
        assert!(select_expired(&names, 10).is_empty());
        assert_eq!(select_expired(&names, 0).len(), 4);
    }
}
