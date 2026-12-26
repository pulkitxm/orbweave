use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use orbweave_sys::https::{self, Downloaded, HttpsError, Request, Response};

pub const PLENTY: u64 = 4 << 20;

pub struct Site {
    pub origin: String,
    pub may_be_out: bool,
}

pub trait Answer {
    fn status(&self) -> u16;
}

impl Answer for Response {
    fn status(&self) -> u16 {
        self.status
    }
}

impl Answer for Downloaded {
    fn status(&self) -> u16 {
        self.status
    }
}

pub fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ow-https-{}-{name}", orbweave_sys::random_u64()))
}

impl Site {
    pub fn request(&self, path: &str) -> Request {
        Request::new(format!("{}{path}", self.origin))
    }

    fn answered<T: Answer>(&self, result: Result<T, HttpsError>) -> Option<Result<T, HttpsError>> {
        let outage = match &result {
            Ok(answer) => matches!(answer.status(), 403 | 408 | 429 | 500..),
            Err(error) => {
                matches!(error, HttpsError::Network(_) | HttpsError::Timeout | HttpsError::Unsupported(_) | HttpsError::InsecureRedirect(_))
            }
        };
        if self.may_be_out && outage {
            let reason = result.map_or_else(|error| error.to_string(), |answer| format!("it answered {}", answer.status()));
            eprintln!("skipping, {} is out: {reason}", self.origin);
            return None;
        }
        Some(result)
    }

    fn get(&self, request: &Request) -> Option<Response> {
        Some(self.answered(https::get(request, PLENTY))?.expect("an answer"))
    }

    fn changed(&self, first: Option<&str>, second: Option<&str>) -> bool {
        let changed = self.may_be_out && first != second;
        if changed {
            eprintln!("skipping, {} changed during the test", self.origin);
        }
        changed
    }

    pub fn get_returns_the_page_with_an_etag_and_honours_if_none_match(&self) {
        let Some(response) = self.get(&self.request("/")) else { return };
        assert_eq!(response.status, 200);
        assert!(!response.body.is_empty());
        assert_eq!(response.final_url, format!("{}/", self.origin));
        assert!(response.header("Content-Type").is_some_and(|value| value.contains("text/html")));
        let etag = response.header("etag").map(str::to_owned);
        if etag.is_none() && self.may_be_out {
            return;
        }
        let mut conditional = self.request("/");
        conditional.if_none_match = Some(etag.clone().expect("an etag"));
        let Some(again) = self.get(&conditional) else { return };
        if again.status == 200 && self.changed(etag.as_deref(), again.header("etag")) {
            return;
        }
        assert_eq!(again.status, 304);
        assert!(again.body.is_empty());
    }

    pub fn bodies_over_the_limit_are_refused(&self) {
        let Some(result) = self.answered(https::get(&self.request("/"), 16)) else { return };
        assert!(matches!(result, Err(HttpsError::TooLarge(16))), "{result:?}");
    }

    pub fn a_download_streams_to_a_file_and_resumes_with_a_range(&self) {
        let cancel = AtomicBool::new(false);
        let (full_path, part_path) = (temp("full"), temp("part"));
        let mut calls = 0;
        let Some(full) = self.answered(https::download(&self.request("/"), &full_path, &mut |_, _| calls += 1, &cancel)) else { return };
        let full = full.expect("a download");
        assert_eq!(full.status, 200);
        assert!(!full.resumed);
        assert!(calls >= 1);
        let bytes = std::fs::read(&full_path).unwrap();
        std::fs::remove_file(&full_path).ok();
        assert_eq!(bytes.len() as u64, full.length);
        assert!(bytes.len() > 64);
        let half = bytes.len() / 2;
        std::fs::write(&part_path, &bytes[..half]).unwrap();
        let mut resume = self.request("/");
        resume.range_from = Some(half as u64);
        resume.if_range = full.header("etag").map(str::to_owned);
        let resumed = self.answered(https::download(&resume, &part_path, &mut |_, _| {}, &cancel));
        let joined = std::fs::read(&part_path).unwrap_or_default();
        std::fs::remove_file(&part_path).ok();
        let Some(resumed) = resumed else { return };
        let resumed = resumed.expect("the rest of the download");
        if self.changed(full.header("etag"), resumed.header("etag")) {
            return;
        }
        assert!(resumed.status == 206 || self.may_be_out && resumed.status == 200, "status {}", resumed.status);
        assert_eq!(resumed.resumed, resumed.status == 206);
        assert_eq!(joined, bytes);
    }

    pub fn a_download_respects_the_size_limit(&self) {
        let path = temp("limit");
        let mut request = self.request("/");
        request.max_bytes = Some(32);
        let result = self.answered(https::download(&request, &path, &mut |_, _| {}, &AtomicBool::new(false)));
        std::fs::remove_file(path).ok();
        let Some(result) = result else { return };
        assert!(matches!(result, Err(HttpsError::TooLarge(32))), "{result:?}");
    }

    pub fn missing_pages_report_their_status(&self) {
        let Some(response) = self.get(&self.request("/this-page-does-not-exist-7f3a")) else { return };
        assert_eq!(response.status, 404);
    }
}
