mod common;

use std::sync::atomic::AtomicBool;

use common::{FakeTransport, Served, temp_dir};
use orbweave_update::download::{Fetched, Job, done_path, fetch_manifest, manifest_url, part_path};
use orbweave_update::manifest::{ARTIFACT_URL_PREFIX, Artifact, Channel, Kind, Target};

const URL: &str = "https://github.com/pulkitxm/orbweave/releases/download/v0.4.2/orbweave-linux-x64";

fn artifact(bytes: &[u8]) -> Artifact {
    Artifact {
        target: Target::LinuxX64,
        kind: Kind::Bin,
        url: URL.into(),
        size: bytes.len() as u64,
        sha256: orbweave_sys::hash::hex(&orbweave_sys::sha256(bytes)),
        signer: None,
    }
}

fn job(dir: &std::path::Path, artifact: Artifact) -> Job {
    Job { artifact, build: 42, dir: dir.to_path_buf(), user_agent: "orbweave/0.4.1 (stable; linux-x64)".into() }
}

#[test]
fn a_download_is_verified_and_kept() {
    let dir = temp_dir("dl");
    let body = b"the new build".to_vec();
    let transport = FakeTransport::default();
    transport.serve(URL, Served::ok(body.clone()).with("ETag", "\"v1\""));
    let mut seen = Vec::new();
    let path = job(&dir, artifact(&body)).run(&transport, &mut |r, t| seen.push((r, t)), &AtomicBool::new(false)).unwrap();
    assert_eq!(path, dir.join("42.bin"));
    assert_eq!(std::fs::read(&path).unwrap(), body);
    assert!(!part_path(&dir, 42, &artifact(&body)).exists());
    assert_eq!(seen.last(), Some(&(13, Some(13))));
    let request = transport.last_request().unwrap();
    assert_eq!(request.user_agent, "orbweave/0.4.1 (stable; linux-x64)");
    assert_eq!(request.max_bytes, Some(13));
    let again = job(&dir, artifact(&body)).run(&transport, &mut |_, _| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(again, path);
    assert_eq!(transport.count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hash_and_size_mismatches_delete_the_file() {
    let dir = temp_dir("dl-bad");
    let transport = FakeTransport::default();
    transport.serve(URL, Served::ok(b"evil build!!!".to_vec()));
    let expected = artifact(b"the new build");
    let error = job(&dir, expected.clone()).run(&transport, &mut |_, _| {}, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(error.code, "hash_mismatch");
    assert!(!part_path(&dir, 42, &expected).exists());
    assert!(!done_path(&dir, 42, &expected).exists());
    transport.serve(URL, Served::ok(b"short".to_vec()));
    let error = job(&dir, expected.clone()).run(&transport, &mut |_, _| {}, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(error.code, "size_mismatch");
    transport.serve(URL, Served::ok(b"a much longer body than expected".to_vec()));
    let error = job(&dir, expected.clone()).run(&transport, &mut |_, _| {}, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(error.code, "size_mismatch");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_partial_file_resumes_with_if_range() {
    let dir = temp_dir("dl-resume");
    let body = b"0123456789abcdef".to_vec();
    let expected = artifact(&body);
    let part = part_path(&dir, 42, &expected);
    std::fs::write(&part, &body[..6]).unwrap();
    std::fs::write(part.with_extension("part.etag"), "\"v1\"").unwrap();
    let transport = FakeTransport::default();
    transport.serve(URL, Served::ok(body.clone()).with("ETag", "\"v1\""));
    let path = job(&dir, expected).run(&transport, &mut |_, _| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), body);
    let request = transport.last_request().unwrap();
    assert_eq!(request.range_from, Some(6));
    assert_eq!(request.if_range.as_deref(), Some("\"v1\""));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_release_urls_are_downloaded() {
    let dir = temp_dir("dl-url");
    let mut bad = artifact(b"x");
    bad.url = "https://example.com/orbweave".into();
    let transport = FakeTransport::default();
    let error = job(&dir, bad).run(&transport, &mut |_, _| {}, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(error.code, "malformed_manifest");
    assert_eq!(transport.count(), 0);
    assert!(URL.starts_with(ARTIFACT_URL_PREFIX));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn http_failures_are_reported() {
    let dir = temp_dir("dl-http");
    let transport = FakeTransport::default();
    transport.serve(URL, Served { status: 404, body: Vec::new(), headers: Vec::new() });
    let error = job(&dir, artifact(b"x")).run(&transport, &mut |_, _| {}, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(error.code, "http_status");
    let offline = FakeTransport::default();
    let error = job(&dir, artifact(b"x")).run(&offline, &mut |_, _| {}, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(error.code, "network");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn manifests_use_etags_and_honor_retry_after() {
    let base = "https://orbweave.pulkit.page/api/v1/update/";
    let url = manifest_url(base, Channel::Beta);
    assert_eq!(url, "https://orbweave.pulkit.page/api/v1/update/manifest/beta.json");
    let transport = FakeTransport::default();
    transport.serve(&url, Served::ok(b"{}".to_vec()).with("ETag", "\"m1\""));
    match fetch_manifest(&transport, base, Channel::Beta, "orbweave/0.4.1", None, 0).unwrap() {
        Fetched::Body { bytes, etag } => {
            assert_eq!(bytes, b"{}");
            assert_eq!(etag.as_deref(), Some("\"m1\""));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(fetch_manifest(&transport, base, Channel::Beta, "orbweave/0.4.1", Some("\"m1\""), 0).unwrap(), Fetched::NotModified);
    assert_eq!(transport.last_request().unwrap().if_none_match.as_deref(), Some("\"m1\""));
    transport.serve(&url, Served { status: 503, body: Vec::new(), headers: vec![("Retry-After".into(), "120".into())] });
    let error = fetch_manifest(&transport, base, Channel::Beta, "orbweave/0.4.1", None, 0).unwrap_err();
    assert_eq!(error.error.code, "http_status");
    assert_eq!(error.retry_after, Some(120));
    let no_release =
        br#"{"error":{"code":"no_release","message":"No release has been published on the beta channel yet.","param":"channel"}}"#;
    transport.serve(&url, Served { status: 503, body: no_release.to_vec(), headers: vec![("Retry-After".into(), "3600".into())] });
    assert_eq!(fetch_manifest(&transport, base, Channel::Beta, "orbweave/0.4.1", None, 0).unwrap(), Fetched::NoRelease);
    transport.serve(&url, Served::ok(vec![b' '; 70_000]));
    let error = fetch_manifest(&transport, base, Channel::Beta, "orbweave/0.4.1", None, 0).unwrap_err();
    assert_eq!(error.error.code, "malformed_manifest");
}
