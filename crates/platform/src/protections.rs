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
pub enum Autoplay {
    Allow,
    BlockAudible,
    Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Protections {
    pub block_third_party_cookies: bool,
    pub safe_browsing: bool,
    pub trim_referrer: bool,
    pub separate_caches: bool,
    pub https_upgrade: bool,
    pub global_privacy_control: bool,
    pub fingerprint_protection: bool,
    pub spell_check: bool,
    pub webrtc_proxied_only: bool,
    pub autoplay: Autoplay,
}

const DEFAULTS: Protections = Protections {
    block_third_party_cookies: true,
    safe_browsing: true,
    trim_referrer: true,
    separate_caches: false,
    https_upgrade: true,
    global_privacy_control: true,
    fingerprint_protection: true,
    spell_check: true,
    webrtc_proxied_only: false,
    autoplay: Autoplay::BlockAudible,
};

static CURRENT: RwLock<Protections> = RwLock::new(DEFAULTS);
static UNSHIELDED: RwLock<Vec<String>> = RwLock::new(Vec::new());

pub fn set_unshielded_sites(sites: &[String]) {
    *UNSHIELDED.write().unwrap_or_else(PoisonError::into_inner) = sites.to_vec();
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn autoplay_for(url: &str) -> Autoplay {
    let unshielded = UNSHIELDED.read().unwrap_or_else(PoisonError::into_inner);
    autoplay_on(url, protections().autoplay, &unshielded)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn autoplay_on(url: &str, wanted: Autoplay, unshielded: &[String]) -> Autoplay {
    let exempt = !unshielded.is_empty() && site(url).is_some_and(|site| unshielded.contains(&site));
    if exempt { Autoplay::Allow } else { wanted }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn site(url: &str) -> Option<String> {
    let authority = origin(url)?.split_once("://")?.1;
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let end = if host.starts_with('[') { host.find(']').map(|at| at + 1) } else { host.find(':') };
    Some(host[..end.unwrap_or(host.len())].trim_start_matches("www.").to_ascii_lowercase())
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn browser_arguments(base: &str, protections: Protections) -> String {
    let mut arguments = base.to_owned();
    if protections.block_third_party_cookies {
        arguments.push_str(" --test-third-party-cookie-phaseout");
    }
    if protections.webrtc_proxied_only {
        for switch in ["force-webrtc-ip-handling-policy", "webrtc-ip-handling-policy"] {
            arguments.push_str(&format!(" --{switch}=disable_non_proxied_udp"));
        }
    }
    if protections.autoplay == Autoplay::Allow {
        arguments.push_str(" --autoplay-policy=no-user-gesture-required");
    }
    arguments
}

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
    fn autoplay_is_allowed_only_where_shields_are_down() {
        let down = ["a.test".to_owned(), "[::1]".to_owned()];
        for url in ["https://a.test/", "http://www.A.test:8080/x?y", "https://user@a.test", "http://[::1]:90/"] {
            assert_eq!(autoplay_on(url, Autoplay::Block, &down), Autoplay::Allow, "{url}");
        }
        for url in ["https://b.test/a.test", "https://sub.a.test/", "about:blank", ""] {
            assert_eq!(autoplay_on(url, Autoplay::Block, &down), Autoplay::Block, "{url}");
        }
        assert_eq!(autoplay_on("https://a.test/", Autoplay::BlockAudible, &[]), Autoplay::BlockAudible);
    }

    #[test]
    fn browser_arguments_follow_the_settings() {
        assert_eq!(browser_arguments("--base", DEFAULTS), "--base --test-third-party-cookie-phaseout");
        let open = Protections { block_third_party_cookies: false, ..DEFAULTS };
        let arguments = browser_arguments("--base", Protections { webrtc_proxied_only: true, autoplay: Autoplay::Allow, ..open });
        assert!(arguments.starts_with("--base --force-webrtc-ip-handling-policy=disable_non_proxied_udp "), "{arguments}");
        assert!(arguments.ends_with(" --autoplay-policy=no-user-gesture-required"), "{arguments}");
        assert_eq!(browser_arguments("--base", Protections { autoplay: Autoplay::Block, ..open }), "--base");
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
