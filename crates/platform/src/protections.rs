use std::sync::{PoisonError, RwLock};

pub const TRIMMED_POLICY: &str = "strict-origin-when-cross-origin";
pub const LAX_POLICIES: &[&str] = &["unsafe-url", "no-referrer-when-downgrade", "always"];
const KNOWN_POLICIES: &[&str] = &[
    "no-referrer",
    "no-referrer-when-downgrade",
    "same-origin",
    "origin",
    "strict-origin",
    "origin-when-cross-origin",
    "strict-origin-when-cross-origin",
    "unsafe-url",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Protections {
    pub block_third_party_cookies: bool,
    pub safe_browsing: bool,
    pub trim_referrer: bool,
    pub global_privacy_control: bool,
    pub spell_check: bool,
}

const DEFAULTS: Protections = Protections {
    block_third_party_cookies: true,
    safe_browsing: true,
    trim_referrer: true,
    global_privacy_control: true,
    spell_check: true,
};

static CURRENT: RwLock<Protections> = RwLock::new(DEFAULTS);

pub fn set_protections(protections: Protections) {
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = protections;
}

pub fn protections() -> Protections {
    *CURRENT.read().unwrap_or_else(PoisonError::into_inner)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn lax_referrer_policy(header: &str) -> bool {
    let known = header.rsplit(',').map(|token| token.trim().to_ascii_lowercase()).find(|token| KNOWN_POLICIES.contains(&token.as_str()));
    known.is_some_and(|token| LAX_POLICIES.contains(&token.as_str()))
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
fn origin(url: &str) -> Option<&str> {
    let start = url.find("://")? + 3;
    let end = url[start..].find(['/', '?', '#']).map_or(url.len(), |offset| start + offset);
    Some(&url[..end])
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(crate) fn trimmed_referrer(referrer: &str, destination: &str) -> Option<String> {
    let source = origin(referrer)?;
    if origin(destination).is_some_and(|destination| destination.eq_ignore_ascii_case(source)) {
        return None;
    }
    let trimmed = format!("{source}/");
    (referrer != trimmed && referrer != source).then_some(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_known_referrer_policy_decides() {
        assert!(lax_referrer_policy("unsafe-url"));
        assert!(lax_referrer_policy(" No-Referrer-When-Downgrade "));
        assert!(lax_referrer_policy("no-referrer, unsafe-url"));
        assert!(lax_referrer_policy("unsafe-url, invented"));
        assert!(!lax_referrer_policy("unsafe-url, no-referrer"));
        assert!(!lax_referrer_policy("same-origin"));
        assert!(!lax_referrer_policy("strict-origin-when-cross-origin"));
        assert!(!lax_referrer_policy(""));
    }

    #[test]
    fn referrers_to_other_origins_keep_only_the_origin() {
        let page = "https://a.test/private?id=7";
        assert_eq!(trimmed_referrer(page, "https://b.test/").as_deref(), Some("https://a.test/"));
        assert_eq!(trimmed_referrer("http://a.test:8080/x", "http://a.test:9090/").as_deref(), Some("http://a.test:8080/"));
        assert_eq!(trimmed_referrer(page, "https://a.test/next"), None);
        assert_eq!(trimmed_referrer("https://a.test/", "https://b.test/"), None);
        assert_eq!(trimmed_referrer("https://a.test", "https://b.test/"), None);
        assert_eq!(trimmed_referrer("", "https://b.test/"), None);
    }
}
