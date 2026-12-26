use std::collections::HashMap;
use std::fmt;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::sync::lock;

#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

impl From<String> for Token {
    fn from(token: String) -> Self {
        Token(token)
    }
}

impl From<&str> for Token {
    fn from(token: &str) -> Self {
        Token(token.to_owned())
    }
}

pub fn new_token() -> String {
    orbweave_sys::random_token()
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let diff = a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

pub fn bearer_token(authorization: &str) -> Option<&str> {
    let (scheme, token) = authorization.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    (!token.is_empty()).then_some(token)
}

pub fn token_matches(expected: &str, authorization: Option<&str>) -> bool {
    match authorization.and_then(bearer_token) {
        Some(presented) => constant_time_eq(expected.as_bytes(), presented.as_bytes()),
        None => false,
    }
}

#[derive(Debug, Clone, Copy)]
struct FailureWindow {
    started: Instant,
    failures: u32,
    locked_until: Option<Instant>,
}

#[derive(Debug)]
pub struct AuthThrottle {
    max_failures: u32,
    window: Duration,
    lockout: Duration,
    peers: Mutex<HashMap<IpAddr, FailureWindow>>,
}

impl Default for AuthThrottle {
    fn default() -> Self {
        Self::new(10, Duration::from_secs(60), Duration::from_secs(300))
    }
}

impl AuthThrottle {
    pub fn new(max_failures: u32, window: Duration, lockout: Duration) -> Self {
        Self { max_failures, window, lockout, peers: Mutex::new(HashMap::new()) }
    }

    pub fn locked_for(&self, peer: IpAddr, now: Instant) -> Option<Duration> {
        let peers = lock(&self.peers);
        let until = peers.get(&peer)?.locked_until?;
        until.checked_duration_since(now).filter(|left| !left.is_zero())
    }

    pub fn record_failure(&self, peer: IpAddr, now: Instant) {
        let mut peers = lock(&self.peers);
        peers.retain(|_, w| w.locked_until.map_or(now.duration_since(w.started) < self.window, |until| until > now));
        let entry = peers.entry(peer).or_insert(FailureWindow { started: now, failures: 0, locked_until: None });
        if now.duration_since(entry.started) >= self.window && entry.locked_until.is_none() {
            *entry = FailureWindow { started: now, failures: 0, locked_until: None };
        }
        entry.failures += 1;
        if entry.failures >= self.max_failures {
            entry.locked_until = Some(now + self.lockout);
        }
    }

    pub fn record_success(&self, peer: IpAddr) {
        let mut peers = lock(&self.peers);
        if peers.get(&peer).is_some_and(|w| w.locked_until.is_none()) {
            peers.remove(&peer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn constant_time_eq_compares_bytes() {
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(!constant_time_eq(b"secret", b"secreT"));
        assert!(!constant_time_eq(b"secret", b"secret!"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn bearer_parsing_is_scheme_insensitive() {
        assert_eq!(bearer_token("Bearer abc"), Some("abc"));
        assert_eq!(bearer_token("bearer   abc  "), Some("abc"));
        assert_eq!(bearer_token("Basic abc"), None);
        assert_eq!(bearer_token("Bearer"), None);
        assert_eq!(bearer_token("Bearer "), None);
    }

    #[test]
    fn token_matches_requires_exact_token() {
        assert!(token_matches("t0k", Some("Bearer t0k")));
        assert!(!token_matches("t0k", Some("Bearer t0")));
        assert!(!token_matches("t0k", None));
    }

    #[test]
    fn new_tokens_are_long_and_distinct() {
        let a = new_token();
        assert_eq!(a.len(), 43);
        assert_ne!(a, new_token());
    }

    #[test]
    fn throttle_locks_after_max_failures_then_expires() {
        let throttle = AuthThrottle::new(3, Duration::from_secs(60), Duration::from_secs(300));
        let peer = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let start = Instant::now();
        for i in 0..2 {
            throttle.record_failure(peer, start + Duration::from_secs(i));
            assert!(throttle.locked_for(peer, start + Duration::from_secs(i)).is_none());
        }
        throttle.record_failure(peer, start + Duration::from_secs(2));
        assert!(throttle.locked_for(peer, start + Duration::from_secs(3)).is_some());
        assert!(throttle.locked_for(peer, start + Duration::from_secs(303)).is_none());
    }

    #[test]
    fn throttle_window_resets_failures() {
        let throttle = AuthThrottle::new(2, Duration::from_secs(10), Duration::from_secs(60));
        let peer = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let start = Instant::now();
        throttle.record_failure(peer, start);
        throttle.record_failure(peer, start + Duration::from_secs(11));
        assert!(throttle.locked_for(peer, start + Duration::from_secs(12)).is_none());
        throttle.record_success(peer);
        throttle.record_failure(peer, start + Duration::from_secs(13));
        assert!(throttle.locked_for(peer, start + Duration::from_secs(13)).is_none());
    }
}
