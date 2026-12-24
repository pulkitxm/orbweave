use std::io;

use super::request::{Request, percent_decode};
use super::response::Response;
use super::server::{Exchange, Handler};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    Literal(String),
    Param(String),
    Rest(String),
}

fn compile(pattern: &str) -> Vec<Segment> {
    pattern
        .trim_start_matches('/')
        .split('/')
        .map(|s| match s.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            Some(name) => match name.strip_prefix('*') {
                Some(rest) => Segment::Rest(rest.to_owned()),
                None => Segment::Param(name.to_owned()),
            },
            None => Segment::Literal(s.to_owned()),
        })
        .collect()
}

fn match_path(pattern: &[Segment], path: &str) -> Option<Vec<(String, String)>> {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let mut params = Vec::new();
    for (i, segment) in pattern.iter().enumerate() {
        match segment {
            Segment::Literal(lit) => {
                if parts.get(i) != Some(&lit.as_str()) {
                    return None;
                }
            }
            Segment::Param(name) => {
                let raw = parts.get(i).filter(|p| !p.is_empty())?;
                params.push((name.clone(), percent_decode(raw, false)?));
            }
            Segment::Rest(name) => {
                let rest = parts.get(i..).map(|p| p.join("/")).unwrap_or_default();
                params.push((name.clone(), percent_decode(&rest, false)?));
                return Some(params);
            }
        }
    }
    (parts.len() == pattern.len()).then_some(params)
}

struct Route {
    method: Option<String>,
    pattern: Vec<Segment>,
    handler: Box<dyn Handler>,
}

#[derive(Default)]
pub struct Router {
    routes: Vec<Route>,
}

impl Router {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn route(mut self, method: &str, pattern: &str, handler: impl Handler) -> Self {
        self.routes.push(Route { method: Some(method.to_owned()), pattern: compile(pattern), handler: Box::new(handler) });
        self
    }

    pub fn any(mut self, pattern: &str, handler: impl Handler) -> Self {
        self.routes.push(Route { method: None, pattern: compile(pattern), handler: Box::new(handler) });
        self
    }

    pub fn get(self, pattern: &str, handler: impl Handler) -> Self {
        self.route("GET", pattern, handler)
    }

    pub fn post(self, pattern: &str, handler: impl Handler) -> Self {
        self.route("POST", pattern, handler)
    }
}

impl Handler for Router {
    fn handle(&self, mut request: Request, exchange: &mut Exchange<'_>) -> io::Result<()> {
        let mut allowed: Vec<&str> = Vec::new();
        for route in &self.routes {
            let Some(params) = match_path(&route.pattern, &request.path) else { continue };
            match &route.method {
                Some(m) if m != &request.method => allowed.push(m.as_str()),
                _ => {
                    request.params = params;
                    return route.handler.handle(request, exchange);
                }
            }
        }
        if allowed.is_empty() {
            return exchange.respond(Response::error(404, "not_found", "no route for this path"));
        }
        allowed.sort_unstable();
        allowed.dedup();
        exchange.respond(Response::error(405, "method_not_allowed", "method not allowed for this path").header("Allow", allowed.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pattern: &str, path: &str) -> Option<Vec<(String, String)>> {
        match_path(&compile(pattern), path)
    }

    #[test]
    fn literal_and_param_matching() {
        assert_eq!(params("/healthz", "/healthz"), Some(vec![]));
        assert_eq!(params("/healthz", "/healthz/x"), None);
        assert_eq!(params("/", "/"), Some(vec![]));
        assert_eq!(params("/api/v1/commands/{id}", "/api/v1/commands/tab.open"), Some(vec![("id".into(), "tab.open".into())]));
        assert_eq!(params("/api/v1/commands/{id}", "/api/v1/commands/"), None);
        assert_eq!(params("/files/{id}", "/files/a%20b"), Some(vec![("id".into(), "a b".into())]));
        assert_eq!(params("/files/{id}", "/files/%zz"), None);
    }

    #[test]
    fn rest_segments_capture_tail() {
        assert_eq!(params("/static/{*path}", "/static/a/b.css"), Some(vec![("path".into(), "a/b.css".into())]));
        assert_eq!(params("/static/{*path}", "/static"), Some(vec![("path".into(), "".into())]));
    }
}
