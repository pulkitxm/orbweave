mod https;

use std::sync::atomic::AtomicBool;

use https::{Site, temp};
use orbweave_sys::https::{HttpsError, Request, download, get};

fn site() -> Site {
    Site { origin: "https://orbweave.pulkit.page".into(), may_be_out: true }
}

#[test]
fn get_returns_the_page_with_an_etag_and_honours_if_none_match() {
    site().get_returns_the_page_with_an_etag_and_honours_if_none_match();
}

#[test]
fn bodies_over_the_limit_are_refused() {
    site().bodies_over_the_limit_are_refused();
}

#[test]
fn a_download_streams_to_a_file_and_resumes_with_a_range() {
    site().a_download_streams_to_a_file_and_resumes_with_a_range();
}

#[test]
fn a_download_respects_the_size_limit() {
    site().a_download_respects_the_size_limit();
}

#[test]
fn missing_pages_report_their_status() {
    site().missing_pages_report_their_status();
}

#[test]
fn a_cancelled_download_stops() {
    let path = temp("cancel");
    let result = download(&site().request("/"), &path, &mut |_, _| {}, &AtomicBool::new(true));
    assert!(matches!(result, Err(HttpsError::Cancelled)));
    assert!(!path.exists());
}

#[test]
fn plain_http_is_refused() {
    assert!(matches!(get(&Request::new("http://orbweave.pulkit.page/"), 1024), Err(HttpsError::InsecureUrl(_))));
}
