#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use orbweave_sys::https::{Downloaded, HttpsError, Request, Response};
use orbweave_update::download::Transport;
use orbweave_update::manifest::Key;
use orbweave_update::schedule::Random;
use orbweave_update::service::{Clock, Network};

pub fn vector(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("vectors").join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

pub fn test_keys() -> Vec<Key> {
    let text = String::from_utf8(vector("keys.txt")).unwrap();
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let (id, hex) = line.split_once(' ').unwrap();
            let id: &'static str = Box::leak(id.to_string().into_boxed_str());
            let point: [u8; 65] = orbweave_sys::sign::decode_hex(hex).unwrap().try_into().unwrap();
            (id, point)
        })
        .collect()
}

pub fn artifact_bytes(build: u64, target: &str, kind: &str) -> Vec<u8> {
    format!("orbweave test artifact {build} {target} {kind}\n").into_bytes()
}

pub fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ow-update-{}-{name}", orbweave_sys::random_u64()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(&dir).unwrap()
}

#[derive(Clone)]
pub struct Served {
    pub status: u16,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

impl Served {
    pub fn ok(body: Vec<u8>) -> Self {
        Served { status: 200, body, headers: Vec::new() }
    }

    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
}

#[derive(Default)]
pub struct FakeTransport {
    pub routes: Mutex<HashMap<String, Served>>,
    pub requests: Mutex<Vec<Request>>,
    failure: Mutex<Option<(usize, HttpsError)>>,
}

impl FakeTransport {
    pub fn serve(&self, url: &str, served: Served) {
        self.routes.lock().unwrap().insert(url.to_string(), served);
    }

    pub fn cut_after(&self, bytes: usize) {
        *self.failure.lock().unwrap() = Some((bytes, HttpsError::Network("connection lost".into())));
    }

    pub fn fill_disk_after(&self, bytes: usize) {
        *self.failure.lock().unwrap() = Some((bytes, HttpsError::Io(std::io::ErrorKind::StorageFull.into())));
    }

    pub fn last_request(&self) -> Option<Request> {
        self.requests.lock().unwrap().last().cloned()
    }

    pub fn count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    fn route(&self, request: &Request) -> Result<Served, HttpsError> {
        self.requests.lock().unwrap().push(request.clone());
        self.routes.lock().unwrap().get(&request.url).cloned().ok_or_else(|| HttpsError::Network(format!("no route for {}", request.url)))
    }
}

impl Transport for FakeTransport {
    fn get(&self, request: &Request, max_body: u64) -> Result<Response, HttpsError> {
        let served = self.route(request)?;
        if served.body.len() as u64 > max_body {
            return Err(HttpsError::TooLarge(max_body));
        }
        let etag = served.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("etag")).map(|(_, v)| v.clone());
        if served.status == 200 && etag.is_some() && request.if_none_match == etag {
            return Ok(Response { status: 304, headers: served.headers, body: Vec::new(), final_url: request.url.clone() });
        }
        Ok(Response { status: served.status, headers: served.headers, body: served.body, final_url: request.url.clone() })
    }

    fn download(
        &self,
        request: &Request,
        dest: &Path,
        progress: &mut dyn FnMut(u64, Option<u64>),
        _cancel: &AtomicBool,
    ) -> Result<Downloaded, HttpsError> {
        let served = self.route(request)?;
        if let Some(limit) = request.max_bytes
            && served.body.len() as u64 > limit
        {
            return Err(HttpsError::TooLarge(limit));
        }
        if let Some((bytes, error)) = self.failure.lock().unwrap().take() {
            std::fs::write(dest, &served.body[..bytes]).map_err(HttpsError::Io)?;
            return Err(error);
        }
        let (status, bytes, resumed) = match request.range_from {
            Some(from) if from > 0 && (from as usize) < served.body.len() => {
                let mut existing = std::fs::read(dest).unwrap_or_default();
                existing.extend_from_slice(&served.body[from as usize..]);
                (206, existing, true)
            }
            _ => (served.status, served.body.clone(), false),
        };
        if status == 200 || status == 206 {
            std::fs::write(dest, &bytes).map_err(HttpsError::Io)?;
            progress(bytes.len() as u64, Some(bytes.len() as u64));
        }
        Ok(Downloaded { status, headers: served.headers, final_url: request.url.clone(), length: bytes.len() as u64, resumed })
    }
}

pub struct SharedClock(pub Arc<Mutex<i64>>);

impl Clock for SharedClock {
    fn now_ms(&self) -> i64 {
        *self.0.lock().unwrap()
    }
}

pub struct FixedRandom(pub u64);

impl Random for FixedRandom {
    fn below(&mut self, bound: u64) -> u64 {
        self.0.min(bound - 1)
    }
}

pub struct FakeNetwork(pub Option<bool>);

impl Network for FakeNetwork {
    fn metered(&self) -> Option<bool> {
        self.0
    }
}
