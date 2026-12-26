use std::net::SocketAddr;
use std::sync::RwLock;
use std::time::Instant;

use serde_json::json;

use super::request::Request;
use super::response::Response;
use crate::auth::{AuthThrottle, Token, token_matches};
use crate::sync::{read, write};

#[derive(Debug, Clone, Default)]
pub struct GuardConfig {
    pub allowed_hosts: Vec<String>,
    pub allowed_origins: Vec<String>,
    pub public_paths: Vec<String>,
    pub jsonrpc_paths: Vec<String>,
    pub realm: String,
}

#[derive(Debug)]
pub struct Guard {
    config: GuardConfig,
    token: RwLock<Option<Token>>,
    throttle: AuthThrottle,
}

pub const ANY_HOST: &str = "*";

pub fn loopback_hosts(port: u16) -> Vec<String> {
    vec![format!("127.0.0.1:{port}"), format!("localhost:{port}"), format!("[::1]:{port}")]
}

impl Guard {
    pub fn new(mut config: GuardConfig, token: Option<Token>, throttle: AuthThrottle) -> Self {
        for host in &mut config.allowed_hosts {
            host.make_ascii_lowercase();
        }
        Self { config, token: RwLock::new(token), throttle }
    }

    pub fn set_token(&self, token: Option<Token>) -> bool {
        std::mem::replace(&mut *write(&self.token), token.clone()) != token
    }

    pub fn is_public(&self, path: &str) -> bool {
        self.config.public_paths.iter().any(|p| p == path)
    }

    pub fn has_token(&self) -> bool {
        read(&self.token).is_some()
    }

    fn rejection(&self, request: &Request, status: u16, kind: &str, message: &str) -> Response {
        if self.config.jsonrpc_paths.iter().any(|p| p == &request.path) {
            let code = if status == 401 || status == 403 { -32001 } else { -32600 };
            return Response::json(status, &json!({ "jsonrpc": "2.0", "error": { "code": code, "message": message } }));
        }
        Response::error(status, kind, message)
    }

    pub fn check(&self, request: &Request, peer: SocketAddr, now: Instant) -> Result<(), Response> {
        let host = match request.header("host") {
            Some(h) if request.headers.count("host") == 1 => h.to_ascii_lowercase(),
            _ => return Err(self.rejection(request, 400, "bad_request", "exactly one Host header is required")),
        };
        if !self.config.allowed_hosts.iter().any(|h| h == ANY_HOST || h == &host) {
            return Err(self.rejection(request, 421, "misdirected", "Host is not allowed"));
        }
        if request.headers.get_all("origin").any(|origin| !self.config.allowed_origins.iter().any(|allowed| allowed == origin)) {
            return Err(self.rejection(request, 403, "forbidden", "Origin is not allowed"));
        }
        if request.method == "OPTIONS" {
            return Err(self.rejection(request, 405, "method_not_allowed", "OPTIONS is not supported").header("Allow", "GET, POST"));
        }
        if self.is_public(&request.path) {
            return Ok(());
        }
        let token = read(&self.token);
        let Some(expected) = token.as_ref() else { return Ok(()) };
        let presented = request.header("authorization").filter(|_| request.headers.count("authorization") == 1);
        if token_matches(expected.as_str(), presented) {
            self.throttle.record_success(peer.ip());
            return Ok(());
        }
        if let Some(left) = self.throttle.locked_for(peer.ip(), now) {
            return Err(self
                .rejection(request, 429, "too_many_requests", "too many failed authentication attempts")
                .header("Retry-After", left.as_secs().max(1).to_string()));
        }
        self.throttle.record_failure(peer.ip(), now);
        Err(self
            .rejection(request, 401, "unauthorized", "a valid bearer token is required")
            .header("WWW-Authenticate", format!("Bearer realm=\"{}\"", self.config.realm)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::request::Headers;
    use std::time::Duration;

    fn guard() -> Guard {
        let config = GuardConfig {
            allowed_hosts: loopback_hosts(8080),
            allowed_origins: vec!["https://allowed.example".into()],
            public_paths: vec!["/healthz".into()],
            jsonrpc_paths: vec!["/mcp".into()],
            realm: "orbweave".into(),
        };
        Guard::new(config, Some("tok".into()), AuthThrottle::new(3, Duration::from_secs(60), Duration::from_secs(60)))
    }

    fn request(method: &str, path: &str, headers: &[(&str, &str)]) -> Request {
        let mut h = Headers::new();
        for (k, v) in headers {
            h.push(*k, *v);
        }
        Request { method: method.into(), path: path.into(), minor_version: 1, headers: h, ..Request::default() }
    }

    fn peer() -> SocketAddr {
        "127.0.0.1:5000".parse().unwrap()
    }

    fn status(result: Result<(), Response>) -> u16 {
        result.err().map_or(200, |r| r.status)
    }

    #[test]
    fn host_allowlist() {
        let g = guard();
        let now = Instant::now();
        assert_eq!(status(g.check(&request("GET", "/healthz", &[]), peer(), now)), 400);
        assert_eq!(status(g.check(&request("GET", "/healthz", &[("Host", "evil.com:8080")]), peer(), now)), 421);
        assert_eq!(status(g.check(&request("GET", "/healthz", &[("Host", "LOCALHOST:8080")]), peer(), now)), 200);
        assert_eq!(status(g.check(&request("GET", "/healthz", &[("Host", "127.0.0.1:8081")]), peer(), now)), 421);
        let two = request("GET", "/healthz", &[("Host", "127.0.0.1:8080"), ("Host", "127.0.0.1:8080")]);
        assert_eq!(status(g.check(&two, peer(), now)), 400);
        let open = Guard::new(
            GuardConfig { allowed_hosts: vec![ANY_HOST.into()], ..GuardConfig::default() },
            None,
            AuthThrottle::new(3, Duration::from_secs(60), Duration::from_secs(60)),
        );
        assert_eq!(status(open.check(&request("GET", "/x", &[("Host", "box.tailnet:7777")]), peer(), now)), 200);
    }

    #[test]
    fn origin_rejection() {
        let g = guard();
        let now = Instant::now();
        let r = request("POST", "/mcp", &[("Host", "127.0.0.1:8080"), ("Origin", "null"), ("Authorization", "Bearer tok")]);
        let rejected = g.check(&r, peer(), now).unwrap_err();
        assert_eq!(rejected.status, 403);
        let body: serde_json::Value = serde_json::from_slice(&rejected.body).unwrap();
        assert_eq!(body["jsonrpc"], "2.0");
        assert!(body.get("id").is_none());
        let ok =
            request("GET", "/x", &[("Host", "127.0.0.1:8080"), ("Origin", "https://allowed.example"), ("Authorization", "Bearer tok")]);
        assert_eq!(status(g.check(&ok, peer(), now)), 200);
    }

    #[test]
    fn options_is_rejected() {
        let g = guard();
        assert_eq!(status(g.check(&request("OPTIONS", "/mcp", &[("Host", "127.0.0.1:8080")]), peer(), Instant::now())), 405);
    }

    #[test]
    fn bearer_auth_and_throttle() {
        let g = guard();
        let now = Instant::now();
        let bad = request("GET", "/api", &[("Host", "127.0.0.1:8080"), ("Authorization", "Bearer nope")]);
        let good = request("GET", "/api", &[("Host", "127.0.0.1:8080"), ("Authorization", "Bearer tok")]);
        let rejected = g.check(&bad, peer(), now).unwrap_err();
        assert_eq!(rejected.status, 401);
        assert_eq!(rejected.get_header("www-authenticate"), Some("Bearer realm=\"orbweave\""));
        assert_eq!(status(g.check(&good, peer(), now)), 200);
        for _ in 0..3 {
            let _ = g.check(&bad, peer(), now);
        }
        let locked = g.check(&bad, peer(), now).unwrap_err();
        assert_eq!(locked.status, 429);
        assert!(locked.get_header("retry-after").is_some());
        assert_eq!(status(g.check(&good, peer(), now)), 200);
        assert_eq!(status(g.check(&bad, peer(), now)), 429);
        assert!(g.set_token(Some("new".into())));
        assert!(!g.set_token(Some("new".into())));
        assert!(g.has_token());
    }

    #[test]
    fn public_paths_and_tokenless_mode() {
        let g = guard();
        assert_eq!(status(g.check(&request("GET", "/healthz", &[("Host", "127.0.0.1:8080")]), peer(), Instant::now())), 200);
        g.set_token(None);
        assert_eq!(status(g.check(&request("GET", "/x", &[("Host", "127.0.0.1:8080")]), peer(), Instant::now())), 200);
    }
}
