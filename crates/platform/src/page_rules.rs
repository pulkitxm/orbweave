use std::path::Path;

use serde_json::{Value, json};

use crate::files::is_attachment_disposition;
use crate::slices::page::{PrintOptions, Rgba};

const MAX_PIXELS: u64 = 120_000_000;
const POINTS_PER_INCH: f64 = 72.0;
const FILE_TIME_UNITS_PER_MS: u64 = 10_000;
const PROGRAM_EXTENSIONS: &[&str] = &[
    "appinstaller",
    "application",
    "appref-ms",
    "appx",
    "appxbundle",
    "bat",
    "chm",
    "cmd",
    "com",
    "cpl",
    "exe",
    "gadget",
    "hta",
    "inf",
    "jar",
    "js",
    "jse",
    "lnk",
    "msc",
    "msh",
    "msh1",
    "msh2",
    "msi",
    "msix",
    "msixbundle",
    "msp",
    "mst",
    "pif",
    "ps1",
    "ps1xml",
    "ps2",
    "psc1",
    "psc2",
    "py",
    "pyw",
    "pyz",
    "reg",
    "scf",
    "scr",
    "sct",
    "settingcontent-ms",
    "shb",
    "url",
    "vb",
    "vbe",
    "vbs",
    "website",
    "ws",
    "wsc",
    "wsf",
    "wsh",
];

pub fn check_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!("image size {width}x{height} is out of range"));
    }
    Ok(())
}

pub fn check_pixels(image: &Rgba) -> Result<(), String> {
    check_size(image.width, image.height)?;
    let expected = image.width as usize * image.height as usize * 4;
    if image.pixels.len() != expected {
        return Err(format!("the pixel buffer holds {} bytes, expected {expected}", image.pixels.len()));
    }
    Ok(())
}

pub fn scaled_size(width: u32, height: u32, target: Option<u32>) -> (u32, u32) {
    match target {
        Some(target) if target > 0 && target < width => {
            let scaled = (f64::from(height) * f64::from(target) / f64::from(width)).round().max(1.0);
            (target, scaled as u32)
        }
        _ => (width, height),
    }
}

pub fn archive_bytes(response: &str) -> Result<Vec<u8>, String> {
    let mut value: Value = serde_json::from_str(response).map_err(|error| format!("bad devtools response: {error}"))?;
    match value.get_mut("data").map(Value::take) {
        Some(Value::String(data)) if !data.is_empty() => Ok(data.into_bytes()),
        _ => Err("the web archive is empty".to_string()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageInches {
    pub width: f64,
    pub height: f64,
    pub margins: [f64; 4],
}

pub fn page_inches(options: &PrintOptions) -> PageInches {
    PageInches {
        width: options.paper_width / POINTS_PER_INCH,
        height: options.paper_height / POINTS_PER_INCH,
        margins: options.margins.map(|margin| margin / POINTS_PER_INCH),
    }
}

pub fn header_block(headers: &[(String, String)]) -> Option<String> {
    let mut block = String::new();
    for (name, value) in headers {
        if name.is_empty() || name.contains([':', '\r', '\n', '\0']) || value.contains(['\r', '\n', '\0']) {
            return None;
        }
        block.push_str(&format!("{name}: {value}\r\n"));
    }
    Some(block)
}

fn quoted_value(text: &str) -> (String, &str) {
    let mut value = String::new();
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return (value, &text[at + 1..]),
            '\\' => value.extend(chars.next().map(|(_, escaped)| escaped)),
            _ => value.push(c),
        }
    }
    (value, "")
}

fn auth_parameter(parameters: &str, wanted: &str) -> Option<String> {
    let mut rest = parameters;
    loop {
        let (name, after) = rest.trim_start_matches([',', ' ', '\t']).split_once('=')?;
        let after = after.trim_start();
        let (value, tail) = match after.strip_prefix('"') {
            Some(quoted) => quoted_value(quoted),
            None => {
                let end = after.find(',').unwrap_or(after.len());
                (after[..end].trim().to_string(), &after[end..])
            }
        };
        if name.trim().eq_ignore_ascii_case(wanted) {
            return Some(value);
        }
        rest = tail;
    }
}

pub fn auth_method_and_realm(challenge: &str) -> Option<(&'static str, String)> {
    let challenge = challenge.trim();
    let (scheme, parameters) = challenge.split_once(char::is_whitespace).unwrap_or((challenge, ""));
    let method = ["basic", "digest", "ntlm"].into_iter().find(|method| method.eq_ignore_ascii_case(scheme))?;
    Some((method, auth_parameter(parameters, "realm").unwrap_or_default()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

pub fn endpoint(url: &str) -> Option<Endpoint> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let authority = rest.split(['/', '?', '#']).next()?;
    let address = authority.rsplit('@').next()?;
    let (host, port) = match address.rsplit_once(':') {
        Some((host, port)) if !port.contains(']') => (host, port),
        _ => (address, ""),
    };
    let port = match (port, scheme.as_str()) {
        ("", "http" | "ws") => 80,
        ("", "https" | "wss") => 443,
        (port, _) => port.parse().ok()?,
    };
    (!host.is_empty()).then(|| Endpoint { scheme, host: host.to_ascii_lowercase(), port })
}

pub fn sign_in_is_over(success: bool, status: i32) -> bool {
    success || !matches!(status, 0 | 401 | 407)
}

pub fn runs_as_program(path: &Path) -> bool {
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let name = name.split(':').next().unwrap_or_default().trim_end_matches(['.', ' ']);
    name.rsplit_once('.').is_some_and(|(_, extension)| PROGRAM_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()))
}

pub fn file_time_ms(high: u32, low: u32) -> u64 {
    ((u64::from(high) << 32) | u64::from(low)) / FILE_TIME_UNITS_PER_MS
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameProcess {
    pub pid: u32,
    pub frames: Vec<u32>,
}

pub fn process_of_frame(frame: u32, processes: &[FrameProcess]) -> Option<u32> {
    let mut holders = processes.iter().filter(|process| process.frames.contains(&frame));
    let holder = holders.next()?;
    holders.next().is_none().then_some(holder.pid)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Download,
    Refused(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PausedResponse {
    pub method: &'static str,
    pub params: Value,
    pub verdict: Verdict,
}

fn attachment(disposition: Option<&str>) -> String {
    match disposition {
        Some(kept) if is_attachment_disposition(kept) => kept.to_string(),
        Some(other) => match other.split_once(';') {
            Some((_, parameters)) => format!("attachment;{parameters}"),
            None => "attachment".to_string(),
        },
        None => "attachment".to_string(),
    }
}

pub fn paused_response(event: &str) -> Option<PausedResponse> {
    let event: Value = serde_json::from_str(event).ok()?;
    let request = event["requestId"].as_str()?;
    if let Some(reason) = event["responseErrorReason"].as_str() {
        let params = json!({ "requestId": request, "errorReason": reason });
        return Some(PausedResponse { method: "Fetch.failRequest", params, verdict: Verdict::Pass });
    }
    let status = event["responseStatusCode"].as_u64().unwrap_or(0);
    if status >= 400 {
        let params = json!({ "requestId": request, "errorReason": "Aborted" });
        let verdict = Verdict::Refused(format!("the server answered {status}"));
        return Some(PausedResponse { method: "Fetch.failRequest", params, verdict });
    }
    if !(200..300).contains(&status) {
        return Some(PausedResponse { method: "Fetch.continueResponse", params: json!({ "requestId": request }), verdict: Verdict::Pass });
    }
    let is_disposition = |header: &Value| header["name"].as_str().is_some_and(|name| name.eq_ignore_ascii_case("content-disposition"));
    let received = event["responseHeaders"].as_array().cloned().unwrap_or_default();
    let disposition = attachment(received.iter().find(|header| is_disposition(header)).and_then(|header| header["value"].as_str()));
    let mut headers: Vec<Value> = received.into_iter().filter(|header| !is_disposition(header)).collect();
    headers.push(json!({ "name": "Content-Disposition", "value": disposition }));
    let params = json!({ "requestId": request, "responseCode": status, "responseHeaders": headers });
    Some(PausedResponse { method: "Fetch.continueResponse", params, verdict: Verdict::Download })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaling_keeps_the_aspect_ratio_and_never_grows() {
        assert_eq!(scaled_size(2560, 1600, Some(1280)), (1280, 800));
        assert_eq!(scaled_size(800, 600, Some(1280)), (800, 600));
        assert_eq!(scaled_size(800, 600, None), (800, 600));
        assert_eq!(scaled_size(1000, 1, Some(10)), (10, 1));
    }

    #[test]
    fn empty_huge_and_short_images_are_refused() {
        assert_eq!(check_size(0, 10), Err("image size 0x10 is out of range".to_string()));
        assert!(check_size(20_000, 20_000).is_err());
        assert!(check_size(1280, 60_000).is_ok());
        let short = Rgba { width: 4, height: 4, pixels: vec![0; 8] };
        assert_eq!(check_pixels(&short), Err("the pixel buffer holds 8 bytes, expected 64".to_string()));
        assert_eq!(check_pixels(&Rgba::new(4, 4)), Ok(()));
    }

    #[test]
    fn archives_come_from_the_snapshot_data() {
        assert_eq!(archive_bytes(r#"{"data":"MIME-Version: 1.0\r\n"}"#), Ok(b"MIME-Version: 1.0\r\n".to_vec()));
        assert_eq!(archive_bytes(r#"{"data":""}"#), Err("the web archive is empty".to_string()));
        assert_eq!(archive_bytes("{}"), Err("the web archive is empty".to_string()));
        assert!(archive_bytes("nope").is_err());
    }

    #[test]
    fn paper_is_measured_in_inches_and_stays_turned() {
        let options =
            PrintOptions { paper_width: 792.0, paper_height: 612.0, landscape: true, margins: [36.0, 72.0, 0.0, 18.0], background: true };
        assert_eq!(page_inches(&options), PageInches { width: 11.0, height: 8.5, margins: [0.5, 1.0, 0.0, 0.25] });
    }

    #[test]
    fn headers_join_into_one_block() {
        let header = |name: &str, value: &str| (name.to_string(), value.to_string());
        let headers = [header("X-Trace", "t-42"), header("Referer", "https://example.com/")];
        assert_eq!(header_block(&headers).as_deref(), Some("X-Trace: t-42\r\nReferer: https://example.com/\r\n"));
        assert_eq!(header_block(&[]).as_deref(), Some(""));
        assert_eq!(header_block(&[header("X-A", "1\r\nX-B: 2")]), None);
        assert_eq!(header_block(&[header("X-A: 1\r\nX-B", "2")]), None);
        assert_eq!(header_block(&[header("", "2")]), None);
    }

    #[test]
    fn challenges_give_a_method_and_a_realm() {
        assert_eq!(auth_method_and_realm(r#"Basic realm="Staff""#), Some(("basic", "Staff".to_string())));
        assert_eq!(
            auth_method_and_realm(r#"Digest nonce="a,realm=x", qop=auth, Realm="The \"inner\" room""#),
            Some(("digest", "The \"inner\" room".to_string()))
        );
        assert_eq!(auth_method_and_realm("BASIC charset=UTF-8, realm=Plain"), Some(("basic", "Plain".to_string())));
        assert_eq!(auth_method_and_realm("NTLM"), Some(("ntlm", String::new())));
        assert_eq!(auth_method_and_realm(r#"Basic realm="open"#), Some(("basic", "open".to_string())));
        assert_eq!(auth_method_and_realm("Negotiate"), None);
        assert_eq!(auth_method_and_realm(""), None);
    }

    #[test]
    fn endpoints_name_the_scheme_host_and_port() {
        let endpoint_of = |scheme: &str, host: &str, port| Some(Endpoint { scheme: scheme.into(), host: host.into(), port });
        assert_eq!(endpoint("HTTPS://Intranet.test/a?b#c"), endpoint_of("https", "intranet.test", 443));
        assert_eq!(endpoint("http://127.0.0.1:8080/x"), endpoint_of("http", "127.0.0.1", 8080));
        assert_eq!(endpoint("http://ada:pw@site.test"), endpoint_of("http", "site.test", 80));
        assert_eq!(endpoint("http://[::1]:81/"), endpoint_of("http", "[::1]", 81));
        assert_eq!(endpoint("https://[::1]/"), endpoint_of("https", "[::1]", 443));
        assert_eq!(endpoint("proxy.test:3128"), None);
        assert_eq!(endpoint("http://site.test:port/"), None);
        assert_eq!(endpoint("http:///x"), None);
    }

    #[test]
    fn a_sign_in_lasts_until_the_server_stops_asking() {
        assert!(sign_in_is_over(true, 0));
        assert!(sign_in_is_over(false, 404));
        assert!(!sign_in_is_over(false, 401));
        assert!(!sign_in_is_over(false, 407));
        assert!(!sign_in_is_over(false, 0));
    }

    #[test]
    fn programs_and_scripts_are_told_apart_from_documents() {
        for name in ["setup.exe", "RUN.BAT", "a.pdf.lnk", "evil.exe.", "evil.cmd . ", "x.exe::$DATA", "site.url", "tool.ps1"] {
            assert!(runs_as_program(Path::new(name)), "{name}");
        }
        for name in ["report.pdf", "photo.jpeg", "archive.zip", "exe", "notes", "page.html", "my.exe.txt"] {
            assert!(!runs_as_program(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn file_times_become_milliseconds() {
        assert_eq!(file_time_ms(0, 25_000), 2);
        assert_eq!(file_time_ms(1, 0), 429_496);
    }

    #[test]
    fn a_page_belongs_to_the_only_process_with_its_main_frame() {
        let processes = [FrameProcess { pid: 10, frames: vec![1, 2] }, FrameProcess { pid: 11, frames: vec![3] }];
        assert_eq!(process_of_frame(2, &processes), Some(10));
        assert_eq!(process_of_frame(3, &processes), Some(11));
        assert_eq!(process_of_frame(9, &processes), None);
        let swapping = [FrameProcess { pid: 10, frames: vec![1] }, FrameProcess { pid: 11, frames: vec![1] }];
        assert_eq!(process_of_frame(1, &swapping), None);
    }

    fn paused(event: Value) -> PausedResponse {
        paused_response(&event.to_string()).unwrap_or_else(|| panic!("no answer for {event}"))
    }

    #[test]
    fn every_good_response_becomes_an_attachment() {
        let shown = paused(json!({
            "requestId": "r1",
            "responseStatusCode": 200,
            "responseHeaders": [{ "name": "Content-Type", "value": "text/html" }, { "name": "content-disposition", "value": "inline; filename=\"a.html\"" }],
        }));
        assert_eq!((shown.method, &shown.verdict), ("Fetch.continueResponse", &Verdict::Download));
        assert_eq!(
            shown.params,
            json!({
                "requestId": "r1",
                "responseCode": 200,
                "responseHeaders": [
                    { "name": "Content-Type", "value": "text/html" },
                    { "name": "Content-Disposition", "value": "attachment; filename=\"a.html\"" },
                ],
            })
        );
        assert_eq!(attachment(Some("attachment; filename=b.zip")), "attachment; filename=b.zip");
        assert_eq!(attachment(Some("inline")), "attachment");
        assert_eq!(attachment(None), "attachment");
    }

    #[test]
    fn redirects_pass_and_errors_are_refused() {
        let redirect = paused(json!({ "requestId": "r2", "responseStatusCode": 302 }));
        assert_eq!((redirect.verdict, redirect.params), (Verdict::Pass, json!({ "requestId": "r2" })));
        let missing = paused(json!({ "requestId": "r3", "responseStatusCode": 404 }));
        assert_eq!((missing.method, missing.verdict), ("Fetch.failRequest", Verdict::Refused("the server answered 404".to_string())));
        let offline = paused(json!({ "requestId": "r4", "responseErrorReason": "NameNotResolved" }));
        assert_eq!((offline.method, offline.verdict), ("Fetch.failRequest", Verdict::Pass));
        assert_eq!(offline.params["errorReason"], "NameNotResolved");
        assert_eq!(paused_response("{}"), None);
    }
}
