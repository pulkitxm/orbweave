use std::sync::atomic::AtomicBool;

use orbweave_sys::https::{self, HttpsError, Request};

const SITE: &str = "https://orbweave.pulkit.page/";

fn online<T>(result: Result<T, HttpsError>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(HttpsError::Network(m)) => {
            eprintln!("skipping, offline: {m}");
            None
        }
        Err(HttpsError::Timeout) => {
            eprintln!("skipping, the site timed out");
            None
        }
        Err(HttpsError::Unsupported(m)) => {
            eprintln!("skipping, no https backend: {m}");
            None
        }
        Err(other) => panic!("unexpected error: {other}"),
    }
}

fn temp(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("ow-https-{}-{name}", orbweave_sys::random_u64()))
}

#[test]
fn get_returns_the_site_with_an_etag_and_honours_if_none_match() {
    let Some(response) = online(https::get(&Request::new(SITE), 4 << 20)) else { return };
    assert_eq!(response.status, 200);
    assert!(!response.body.is_empty());
    assert!(response.final_url.starts_with("https://orbweave.pulkit.page/"));
    assert!(response.header("Content-Type").is_some_and(|v| v.contains("text/html")));
    let Some(etag) = response.header("etag").map(str::to_string) else { return };
    let mut conditional = Request::new(SITE);
    conditional.if_none_match = Some(etag);
    let Some(again) = online(https::get(&conditional, 4 << 20)) else { return };
    assert_eq!(again.status, 304);
    assert!(again.body.is_empty());
}

#[test]
fn bodies_over_the_limit_are_refused() {
    match https::get(&Request::new(SITE), 16) {
        Err(HttpsError::TooLarge(16)) => {}
        Err(HttpsError::Network(_) | HttpsError::Timeout | HttpsError::Unsupported(_)) => {}
        other => panic!("expected TooLarge, got {other:?}"),
    }
}

#[test]
fn download_streams_to_a_file_and_resumes_with_a_range() {
    let cancel = AtomicBool::new(false);
    let full_path = temp("full");
    let mut calls = 0;
    let Some(full) = online(https::download(&Request::new(SITE), &full_path, &mut |_, _| calls += 1, &cancel)) else { return };
    assert_eq!(full.status, 200);
    assert!(!full.resumed);
    assert!(calls >= 1);
    let bytes = std::fs::read(&full_path).unwrap();
    assert_eq!(bytes.len() as u64, full.length);
    assert!(bytes.len() > 64);
    let half = bytes.len() / 2;
    let part_path = temp("part");
    std::fs::write(&part_path, &bytes[..half]).unwrap();
    let mut resume = Request::new(SITE);
    resume.range_from = Some(half as u64);
    resume.if_range = full.header("etag").map(str::to_string);
    let Some(resumed) = online(https::download(&resume, &part_path, &mut |_, _| {}, &cancel)) else { return };
    assert!(resumed.status == 206 || resumed.status == 200, "status {}", resumed.status);
    assert_eq!(resumed.resumed, resumed.status == 206);
    let joined = std::fs::read(&part_path).unwrap();
    if resumed.status == 206 || resume.if_range.is_some() {
        assert_eq!(joined.len(), bytes.len());
    }
    std::fs::remove_file(full_path).ok();
    std::fs::remove_file(part_path).ok();
}

#[test]
fn download_respects_the_size_limit() {
    let cancel = AtomicBool::new(false);
    let path = temp("limit");
    let mut request = Request::new(SITE);
    request.max_bytes = Some(32);
    match https::download(&request, &path, &mut |_, _| {}, &cancel) {
        Err(HttpsError::TooLarge(32)) => {}
        Err(HttpsError::Network(_) | HttpsError::Timeout | HttpsError::Unsupported(_)) => {}
        other => panic!("expected TooLarge, got {other:?}"),
    }
    std::fs::remove_file(path).ok();
}

#[test]
fn a_cancelled_download_stops() {
    let cancel = AtomicBool::new(true);
    let path = temp("cancel");
    assert!(matches!(https::download(&Request::new(SITE), &path, &mut |_, _| {}, &cancel), Err(HttpsError::Cancelled)));
    assert!(!path.exists());
}

#[test]
fn plain_http_is_refused() {
    assert!(matches!(https::get(&Request::new("http://orbweave.pulkit.page/"), 1024), Err(HttpsError::InsecureUrl(_))));
}

#[test]
fn missing_pages_report_their_status() {
    let Some(response) = online(https::get(&Request::new("https://orbweave.pulkit.page/this-page-does-not-exist-7f3a"), 4 << 20)) else {
        return;
    };
    assert_eq!(response.status, 404);
}
