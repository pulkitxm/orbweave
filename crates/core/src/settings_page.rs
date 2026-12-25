use std::collections::BTreeMap;
use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct VaultEntry {
    pub id: String,
    pub origin: String,
    pub username: String,
    pub totp: bool,
    pub last_used_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct CardEntry {
    pub id: String,
    pub name: String,
    pub last4: String,
    pub exp_month: u8,
    pub exp_year: u16,
    pub last_used_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct PasskeyEntry {
    pub id: String,
    pub rp: String,
    pub username: String,
    pub credential: String,
    pub last_used_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PageSettings {
    pub vault: Vec<VaultEntry>,
    pub passkeys: Vec<PasskeyEntry>,
    pub save_passwords: bool,
    pub autofill_passwords: bool,
    pub autofill_addresses: bool,
    pub autofill_cards: bool,
    pub cards: Vec<CardEntry>,
    pub never_save: Vec<String>,
    pub profiles: BTreeMap<String, BTreeMap<String, String>>,
    pub page_world_eval: bool,
    pub upload_roots: Vec<String>,
    pub max_parallel: u32,
}

impl Default for PageSettings {
    fn default() -> Self {
        Self {
            vault: Vec::new(),
            passkeys: Vec::new(),
            save_passwords: true,
            autofill_passwords: true,
            autofill_addresses: true,
            autofill_cards: true,
            cards: Vec::new(),
            never_save: Vec::new(),
            profiles: BTreeMap::new(),
            page_world_eval: false,
            upload_roots: Vec::new(),
            max_parallel: 16,
        }
    }
}

impl PageSettings {
    pub fn credential(&self, id: &str) -> Option<&VaultEntry> {
        self.vault.iter().find(|entry| entry.id == id)
    }

    pub fn card(&self, id: &str) -> Option<&CardEntry> {
        self.cards.iter().find(|card| card.id == id)
    }

    pub fn credentials_for(&self, host: &str) -> Vec<&VaultEntry> {
        self.vault.iter().filter(|entry| origin_matches(&entry.origin, host)).collect()
    }
}

pub fn origin_host(origin: &str) -> &str {
    let rest = origin.split_once("://").map_or(origin, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    }
}

pub fn origin_matches(credential: &str, host: &str) -> bool {
    let wanted = origin_host(credential).trim_start_matches("www.").to_ascii_lowercase();
    let actual = origin_host(host).trim_start_matches("www.").to_ascii_lowercase();
    !wanted.is_empty() && (actual == wanted || actual.ends_with(&format!(".{wanted}")))
}

fn scheme_of(origin: &str) -> Option<String> {
    origin.split_once("://").map(|(scheme, _)| scheme.to_ascii_lowercase())
}

fn port_of(origin: &str) -> Option<u16> {
    let rest = origin.split_once("://").map_or(origin, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    match host.rsplit_once(':') {
        Some((name, port)) if !name.ends_with(']') || name.starts_with('[') => port.parse().ok(),
        _ => None,
    }
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    }
}

fn is_loopback(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "::1"
        || host.parse::<Ipv4Addr>().is_ok_and(|address| address.is_loopback())
}

pub fn secure_page(page: &str) -> bool {
    match scheme_of(page).as_deref() {
        Some("https") => !origin_host(page).is_empty(),
        Some("http") => is_loopback(origin_host(page)),
        _ => false,
    }
}

pub fn origin_allows(credential: &str, page: &str) -> bool {
    if !origin_matches(credential, page) {
        return false;
    }
    let Some(page_scheme) = scheme_of(page) else {
        return false;
    };
    let scheme_ok = match scheme_of(credential) {
        Some(wanted) => wanted == page_scheme,
        None => page_scheme == "https" || (page_scheme == "http" && is_loopback(origin_host(page))),
    };
    if !scheme_ok {
        return false;
    }
    match port_of(credential) {
        Some(wanted) => port_of(page).or_else(|| default_port(&page_scheme)) == Some(wanted),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_match_hosts_and_subdomains_but_not_lookalikes() {
        assert!(origin_matches("example.com", "https://example.com/login"));
        assert!(origin_matches("https://example.com", "accounts.example.com"));
        assert!(origin_matches("example.com", "http://www.example.com:8080/x"));
        assert!(!origin_matches("example.com", "https://example.com.evil.test/"));
        assert!(!origin_matches("example.com", "https://notexample.com/"));
        assert!(!origin_matches("", "https://example.com/"));
        assert_eq!(origin_host("http://user@127.0.0.1:4000/path"), "127.0.0.1");
    }

    #[test]
    fn filling_needs_a_secure_or_matching_scheme_and_port() {
        assert!(origin_allows("example.com", "https://login.example.com"));
        assert!(!origin_allows("example.com", "http://example.com/login"));
        assert!(!origin_allows("https://example.com", "http://example.com/login"));
        assert!(origin_allows("http://intranet.test", "http://intranet.test/"));
        assert!(origin_allows("127.0.0.1", "http://127.0.0.1:4000"));
        assert!(origin_allows("http://127.0.0.1:4000", "http://127.0.0.1:4000"));
        assert!(!origin_allows("http://127.0.0.1:4000", "http://127.0.0.1:5000"));
        assert!(origin_allows("https://example.com:443", "https://example.com/"));
        assert!(!origin_allows("example.com", "null"));
        assert!(!origin_allows("example.com", "https://example.com.evil.test"));
    }

    #[test]
    fn secure_pages_use_https_or_stay_on_this_machine() {
        for page in
            ["https://shop.test/pay", "http://127.0.0.1:4000/", "http://localhost:3000", "http://app.localhost/", "http://[::1]:80/"]
        {
            assert!(secure_page(page), "{page}");
        }
        for page in
            ["http://shop.test/", "http://127.evil.test/", "http://127.0.0.1.evil.test/", "file:///etc", "https://", "about:blank", ""]
        {
            assert!(!secure_page(page), "{page}");
        }
        assert!(!origin_allows("127.evil.test", "http://127.evil.test/"));
    }

    #[test]
    fn settings_round_trip_with_defaults() {
        let settings: PageSettings = serde_json::from_str(r#"{"vault":[{"id":"c1","origin":"example.com","username":"ada"}]}"#).unwrap();
        assert_eq!(settings.max_parallel, 16);
        assert!(settings.autofill_addresses && settings.autofill_cards && settings.card("c1").is_none());
        assert_eq!(settings.credential("c1").map(|entry| entry.username.as_str()), Some("ada"));
        assert_eq!(settings.credentials_for("https://example.com/").len(), 1);
        assert!(settings.credential("c2").is_none());
    }
}
