use std::sync::atomic::{AtomicBool, Ordering};

static CLEANING: AtomicBool = AtomicBool::new(false);

pub const TRACKING_PARAMETERS: &[&str] = &[
    "fbclid",
    "gclid",
    "gclsrc",
    "dclid",
    "gbraid",
    "wbraid",
    "msclkid",
    "yclid",
    "twclid",
    "ttclid",
    "igshid",
    "li_fat_id",
    "mc_eid",
    "mc_cid",
    "_hsenc",
    "_hsmi",
    "__hssc",
    "__hstc",
    "__hsfp",
    "hsctatracking",
    "mkt_tok",
    "oly_anon_id",
    "oly_enc_id",
    "_openstat",
    "vero_id",
    "vero_conv",
    "rb_clickid",
    "s_cid",
    "ss_email_id",
    "ml_subscriber",
    "ml_subscriber_hash",
    "ck_subscriber_id",
    "epik",
    "srsltid",
    "_kx",
    "wickedid",
];

pub const TRACKING_PREFIXES: &[&str] = &["utm_", "__s_", "pk_"];

pub fn set_link_cleaning(enabled: bool) {
    CLEANING.store(enabled, Ordering::SeqCst);
}

pub fn link_cleaning() -> bool {
    CLEANING.load(Ordering::SeqCst)
}

fn tracking(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    TRACKING_PARAMETERS.contains(&name.as_str()) || TRACKING_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

pub fn clean_url(url: &str) -> Option<String> {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return None;
    }
    let (rest, fragment) = match url.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (url, None),
    };
    let (base, query) = rest.split_once('?')?;
    let pairs: Vec<&str> = query.split('&').collect();
    let kept: Vec<&str> =
        pairs.iter().copied().filter(|pair| !pair.is_empty() && !tracking(pair.split('=').next().unwrap_or_default())).collect();
    if kept.len() == pairs.iter().filter(|pair| !pair.is_empty()).count() {
        return None;
    }
    let mut clean = base.to_owned();
    if !kept.is_empty() {
        clean.push('?');
        clean.push_str(&kept.join("&"));
    }
    if let Some(fragment) = fragment {
        clean.push('#');
        clean.push_str(fragment);
    }
    Some(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracking_parameters_are_removed_and_the_rest_is_kept() {
        assert_eq!(
            clean_url("https://shop.test/item?id=7&utm_source=mail&UTM_Medium=x&fbclid=abc#reviews").as_deref(),
            Some("https://shop.test/item?id=7#reviews")
        );
        assert_eq!(clean_url("https://a.test/?gclid=1").as_deref(), Some("https://a.test/"));
        assert_eq!(clean_url("https://a.test/?q=utm_source&page=2"), None);
        assert_eq!(clean_url("https://a.test/path"), None);
        assert_eq!(clean_url("about:blank?utm_source=x"), None);
        assert_eq!(clean_url("https://a.test/#?utm_source=x"), None);
    }

    #[test]
    fn link_cleaning_round_trips() {
        let before = link_cleaning();
        set_link_cleaning(true);
        assert!(link_cleaning());
        set_link_cleaning(false);
        assert!(!link_cleaning());
        set_link_cleaning(before);
    }
}
