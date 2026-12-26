use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use orbweave_sys::https::{Downloaded, HttpsError, Request, Response};

use crate::manifest::{Artifact, Channel, MAX_ENVELOPE_BYTES, is_release_download};
use crate::state::ErrorInfo;

pub const MANIFEST_TIMEOUT: Duration = Duration::from_secs(30);
pub const DOWNLOAD_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

pub trait Transport: Send + Sync {
    fn get(&self, request: &Request, max_body: u64) -> Result<Response, HttpsError>;
    fn download(
        &self,
        request: &Request,
        dest: &Path,
        progress: &mut dyn FnMut(u64, Option<u64>),
        cancel: &AtomicBool,
    ) -> Result<Downloaded, HttpsError>;
}

pub struct SystemTransport;

impl Transport for SystemTransport {
    fn get(&self, request: &Request, max_body: u64) -> Result<Response, HttpsError> {
        orbweave_sys::https::get(request, max_body)
    }

    fn download(
        &self,
        request: &Request,
        dest: &Path,
        progress: &mut dyn FnMut(u64, Option<u64>),
        cancel: &AtomicBool,
    ) -> Result<Downloaded, HttpsError> {
        orbweave_sys::https::download(request, dest, progress, cancel)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    Body { bytes: Vec<u8>, etag: Option<String> },
    NotModified,
    NoRelease,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchError {
    pub error: ErrorInfo,
    pub retry_after: Option<u64>,
}

pub fn network_error(error: &HttpsError) -> ErrorInfo {
    match error {
        HttpsError::TooLarge(limit) => ErrorInfo::new("malformed_manifest", format!("the response is larger than {limit} bytes")),
        HttpsError::Io(e) => ErrorInfo::from_io("apply_failed", "could not save the download", e),
        HttpsError::Cancelled => ErrorInfo::new("network", "the request was cancelled"),
        other => ErrorInfo::new("network", other.to_string()),
    }
}

pub fn manifest_url(base: &str, channel: Channel) -> String {
    let base = if base.ends_with('/') { base.to_string() } else { format!("{base}/") };
    format!("{base}manifest/{}.json", channel.as_str())
}

pub fn fetch_manifest(
    transport: &dyn Transport,
    base: &str,
    channel: Channel,
    user_agent: &str,
    etag: Option<&str>,
    now_secs: i64,
) -> Result<Fetched, FetchError> {
    let mut request = Request::new(manifest_url(base, channel)).header("Accept", "application/json");
    request.user_agent = user_agent.to_string();
    request.timeout = MANIFEST_TIMEOUT;
    request.if_none_match = etag.map(str::to_string);
    let response =
        transport.get(&request, MAX_ENVELOPE_BYTES as u64).map_err(|e| FetchError { error: network_error(&e), retry_after: None })?;
    let retry_after = response.header("retry-after").and_then(|v| crate::schedule::retry_after_secs(v, now_secs));
    match response.status {
        200 => {
            let etag = response.header("etag").map(str::to_string);
            Ok(Fetched::Body { bytes: response.body, etag })
        }
        304 => Ok(Fetched::NotModified),
        503 if error_code(&response.body).as_deref() == Some("no_release") => Ok(Fetched::NoRelease),
        429 => Err(FetchError { error: ErrorInfo::new("rate_limited", "the update server asked to slow down"), retry_after }),
        status => Err(FetchError { error: ErrorInfo::new("http_status", format!("the update server answered {status}")), retry_after }),
    }
}

fn error_code(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    value.get("error")?.get("code")?.as_str().map(str::to_string)
}

pub fn part_path(dir: &Path, build: u64, artifact: &Artifact) -> PathBuf {
    dir.join(format!("{build}.{}.part", artifact.kind.as_str()))
}

pub fn done_path(dir: &Path, build: u64, artifact: &Artifact) -> PathBuf {
    dir.join(format!("{build}.{}", artifact.kind.as_str()))
}

pub fn verify_file(path: &Path, artifact: &Artifact) -> Result<(), ErrorInfo> {
    let length = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if length != artifact.size {
        let _ = std::fs::remove_file(path);
        return Err(ErrorInfo::new("size_mismatch", format!("downloaded {length} bytes, expected {}", artifact.size)));
    }
    let digest =
        orbweave_sys::hash::sha256_file(path).map_err(|e| ErrorInfo::new("hash_mismatch", format!("could not hash the download: {e}")))?;
    if orbweave_sys::hash::hex(&digest) != artifact.sha256 {
        let _ = std::fs::remove_file(path);
        return Err(ErrorInfo::new("hash_mismatch", "the download does not match the manifest's SHA-256"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub artifact: Artifact,
    pub build: u64,
    pub dir: PathBuf,
    pub user_agent: String,
}

impl Job {
    pub fn run(
        &self,
        transport: &dyn Transport,
        progress: &mut dyn FnMut(u64, Option<u64>),
        cancel: &AtomicBool,
    ) -> Result<PathBuf, ErrorInfo> {
        if !is_release_download(&self.artifact.url) {
            return Err(ErrorInfo::new("malformed_manifest", "the artifact URL is not a release download"));
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| ErrorInfo::from_io("apply_failed", "could not create the download folder", &e))?;
        let part = part_path(&self.dir, self.build, &self.artifact);
        let done = done_path(&self.dir, self.build, &self.artifact);
        self.clear_other_builds(&[&part, &done]);
        if verify_file(&done, &self.artifact).is_ok() {
            return Ok(done);
        }
        let resumed = match self.fetch(transport, &part, progress, cancel) {
            Err(error) if error.code == "disk_full" => {
                let _ = std::fs::remove_file(&part);
                return Err(error);
            }
            other => other?,
        };
        if let Err(error) = verify_file(&part, &self.artifact) {
            if !resumed {
                return Err(error);
            }
            self.fetch(transport, &part, progress, cancel)?;
            verify_file(&part, &self.artifact)?;
        }
        std::fs::rename(&part, &done).map_err(|e| ErrorInfo::from_io("apply_failed", "could not keep the download", &e))?;
        Ok(done)
    }

    fn fetch(
        &self,
        transport: &dyn Transport,
        part: &Path,
        progress: &mut dyn FnMut(u64, Option<u64>),
        cancel: &AtomicBool,
    ) -> Result<bool, ErrorInfo> {
        let mut request = Request::new(self.artifact.url.clone());
        request.user_agent = self.user_agent.clone();
        request.timeout = DOWNLOAD_IDLE_TIMEOUT;
        request.max_bytes = Some(self.artifact.size);
        let have = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
        if have > 0 && have < self.artifact.size {
            request.range_from = Some(have);
        } else if have >= self.artifact.size {
            let _ = std::fs::remove_file(part);
        }
        match transport.download(&request, part, progress, cancel) {
            Ok(downloaded) if matches!(downloaded.status, 200 | 206) => Ok(downloaded.resumed),
            Ok(downloaded) => Err(ErrorInfo::new("http_status", format!("the download answered {}", downloaded.status))),
            Err(HttpsError::TooLarge(_)) => {
                let _ = std::fs::remove_file(part);
                Err(ErrorInfo::new("size_mismatch", format!("the server sent more than {} bytes", self.artifact.size)))
            }
            Err(e) => Err(network_error(&e)),
        }
    }

    fn clear_other_builds(&self, keep: &[&Path]) {
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if !keep.contains(&entry.path().as_path()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}
