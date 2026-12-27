#[allow(dead_code)]
#[path = "../../net/tests/common/mutate.rs"]
mod mutate;

use mutate::{Rng, mutate, rounds};
use orbweave_backup::Error;
use orbweave_backup::bundle::{EntryInfo, EntryKind, MANIFEST_FORMAT, Manifest, PlannedEntry, WriteOptions, write_bundle};
use orbweave_backup::cron::Schedule;
use orbweave_backup::import::{Browser, import_bytes, lz4, plist};
use orbweave_backup::retention::{parse_bundle_time, select_expired};
use orbweave_backup::targets::{Destination, Device, DeviceFolder, Target, folder, github};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ARC: &[u8] = include_bytes!("fixtures/arc-sidebar.json");
const CHROME: &[u8] = include_bytes!("fixtures/chrome-bookmarks.json");
const FIREFOX: &[u8] = include_bytes!("fixtures/firefox-bookmarks.jsonlz4");
const SAFARI: &[u8] = include_bytes!("fixtures/safari-bookmarks.plist");
const ARC_EXPORT: &[u8] = b"# Work\n## Favorites\n- https://example.com/\n### Deep\n- https://a.test/\n# Home\n- https://b.test/\n";

const PIECES: &[&[u8]] = &[
    b"\0",
    b"\xff",
    b"\xff\xff\xff\xff\xff\xff\xff\xff",
    b"\xed\xa0\x80",
    b"[[[[[[[[",
    b"{\"children\":[",
    b"]}",
    b"18446744073709551616",
    b"-9223372036854775808",
    b"1e999",
    b"\"id\":\"1\",\"id\":\"1\",",
    b"\x1b[2J",
    b"\x1f\x13",
    b"\xaf\x13\x7f\xff\xff\xff\xff\xff\xff\xff",
    b"\xd1\x00\x00",
    b"# ",
    b"#################",
    b"- https://example.com/\n",
];

struct Folder(PathBuf);

impl Folder {
    fn new(tag: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("ow-hostile-{tag}-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn bplist(objects: &[Vec<u8>], top: usize) -> Vec<u8> {
    let mut out = b"bplist00".to_vec();
    let mut offsets = Vec::new();
    for object in objects {
        offsets.push(out.len() as u64);
        out.extend_from_slice(object);
    }
    let table = out.len() as u64;
    offsets.iter().for_each(|offset| out.extend_from_slice(&offset.to_be_bytes()));
    out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 8, 2]);
    out.extend_from_slice(&(objects.len() as u64).to_be_bytes());
    out.extend_from_slice(&(top as u64).to_be_bytes());
    out.extend_from_slice(&table.to_be_bytes());
    out
}

fn sized(kind: u8, len: usize) -> Vec<u8> {
    let mut out = vec![kind << 4 | 0x0F, 0x12];
    out.extend_from_slice(&(len as u32).to_be_bytes());
    out
}

fn array(references: impl ExactSizeIterator<Item = u16>) -> Vec<u8> {
    let mut out = sized(0xA, references.len());
    references.for_each(|index| out.extend_from_slice(&index.to_be_bytes()));
    out
}

#[test]
fn mutated_browser_files_are_imported_or_refused() {
    let mut rng = Rng::new(0x1b0b);
    let files: [(Browser, &[u8]); 5] = [
        (Browser::Arc, ARC),
        (Browser::Arc, ARC_EXPORT),
        (Browser::Chrome, CHROME),
        (Browser::Firefox, FIREFOX),
        (Browser::Safari, SAFARI),
    ];
    for _ in 0..rounds(1500) {
        for (browser, file) in files {
            let bytes = mutate(&mut rng, file, PIECES);
            if let Ok(imported) = import_bytes(browser, &bytes) {
                let written = serde_json::to_vec(&imported.spaces).unwrap();
                assert!(written.len() < 4096 + bytes.len() * 400, "{} bytes became {}", bytes.len(), written.len());
            }
        }
    }
}

#[test]
fn a_shared_string_in_a_property_list_is_not_copied_without_end() {
    let mut text = sized(0x4, 4 << 20);
    text.resize(text.len() + (4 << 20), b'a');
    let file = bplist(&[array(std::iter::repeat_n(1, 60_000)), text], 0);
    assert!(plist::parse_binary(&file).unwrap_err().contains("too many bytes"));
}

#[test]
fn a_property_list_that_holds_itself_is_refused_before_it_fills_memory() {
    let file = bplist(&[array(std::iter::repeat_n(0, 8 << 20))], 0);
    let started = Instant::now();
    assert!(plist::parse_binary(&file).unwrap_err().contains("too many objects"));
    assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
}

#[test]
fn lz4_output_is_only_reserved_when_the_input_can_fill_it() {
    let mut file = lz4::MOZ_LZ4_MAGIC.to_vec();
    file.extend_from_slice(&(lz4::MAX_OUTPUT as u32).to_le_bytes());
    file.extend_from_slice(&[0x10, b'a']);
    assert!(lz4::decompress_moz_lz4(&file).unwrap_err().contains("too large"));

    let filler = 4096;
    let mut packed = vec![0x1F, b'a', 1, 0];
    packed.resize(packed.len() + filler, 255);
    packed.push(0);
    let full = 1 + 4 + 15 + filler * 255;
    assert_eq!(lz4::decompress_block(&packed, full).unwrap(), vec![b'a'; full]);
}

#[test]
fn random_lz4_blocks_never_pass_the_declared_size() {
    let mut rng = Rng::new(0x1254);
    for _ in 0..rounds(20_000) {
        let len = rng.below(80);
        let block = rng.bytes(len);
        let expected = rng.below(4096);
        if let Ok(out) = lz4::decompress_block(&block, expected) {
            assert_eq!(out.len(), expected);
        }
    }
}

#[test]
fn bundle_names_from_other_computers_never_panic() {
    assert_eq!(parse_bundle_time("orbweave-\u{65e5}\u{65e5}abT120000.000Z.owbk"), None);
    assert_eq!(parse_bundle_time("orbweave-20260101T\u{65e5}\u{65e5}.000Z.owbk"), None);
    let good = b"orbweave-20260102T030405.678Z.owbk";
    assert!(parse_bundle_time(std::str::from_utf8(good).unwrap()).is_some());
    let mut rng = Rng::new(0xba5e);
    let pieces: &[&[u8]] = &["\u{e9}".as_bytes(), "\u{65e5}".as_bytes(), "\u{1f512}".as_bytes(), b"T", b"Z", b".", b"9999", b"\0", b"/"];
    let mut names = Vec::new();
    for _ in 0..rounds(20_000) {
        let name = String::from_utf8_lossy(&mutate(&mut rng, good, pieces)).into_owned();
        let _ = parse_bundle_time(&name);
        if names.len() < 2000 {
            names.push(name);
        }
    }
    let expired = select_expired(&names, 1, 1_800_000_000_000);
    assert!(expired.iter().all(|name| parse_bundle_time(name).is_some()));
}

#[test]
fn hostile_schedules_are_refused_or_run_later() {
    let odd = Schedule::parse("5/4294967295 1/4294967295 * * *").unwrap();
    assert_eq!(odd.set(orbweave_backup::cron::Field::Minute).values(), vec![5]);
    assert_eq!(odd.set(orbweave_backup::cron::Field::Hour).values(), vec![1]);
    let mut rng = Rng::new(0xc404);
    let pieces: &[&[u8]] = &[b"4294967295", b"/", b"-", b",", b"*", b"@", b"31", b"jan", b" ", "\u{130}".as_bytes(), b"0"];
    for _ in 0..rounds(5_000) {
        let text = String::from_utf8_lossy(&mutate(&mut rng, b"*/5 1-4 31 2,4 mon", pieces)).into_owned();
        if let Ok(schedule) = Schedule::parse(&text) {
            for now in [0, 1_767_225_600_000, 253_402_300_799_000] {
                if let Some(next) = schedule.next_run_ms(now) {
                    assert!(next > now, "{text} after {now} gave {next}");
                }
            }
        }
    }
}

fn plain(path: &Path) -> Vec<PlannedEntry> {
    let entries = vec![
        PlannedEntry::bytes("settings.json", EntryKind::Settings, b"{}".to_vec()),
        PlannedEntry::bytes("state.json", EntryKind::State, serde_json::to_vec(&orbweave_core::State::default()).unwrap()),
        PlannedEntry::bytes("website-data/s_1/a/b", EntryKind::WebsiteData, b"data".to_vec()),
    ];
    write_bundle(path, &entries, &WriteOptions::default()).unwrap();
    entries
}

fn listed(root: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(root).unwrap().map(|entry| entry.unwrap().path()).collect();
    found.sort();
    found
}

#[test]
fn mutated_bundles_are_refused_and_stay_in_their_folder() {
    let folder = Folder::new("bundle");
    let good = folder.join("good.owbk");
    plain(&good);
    let bytes = std::fs::read(&good).unwrap();
    let bad = folder.join("bad.owbk");
    let pieces: &[&[u8]] =
        &[b"../", b"/", b"\\", b"..", b"\0", b"18446744073709551615", b"\"size\":", b"state", b"\xff\xff\xff\xff", b"C:"];
    let mut rng = Rng::new(0xb0b0);
    for round in 0..rounds(300) {
        std::fs::write(&bad, mutate(&mut rng, &bytes, pieces)).unwrap();
        let staging = folder.join("staging");
        if let Ok(restored) = orbweave_backup::restore::restore(&bad, None, &staging) {
            assert!(restored.website_data.iter().all(|(_, path)| path.starts_with(&staging)));
            std::fs::remove_dir_all(&staging).unwrap();
        }
        assert_eq!(listed(&folder.0), vec![bad.clone(), good.clone()], "round {round}");
    }
}

#[test]
fn bundle_names_that_leave_the_folder_are_refused() {
    for name in ["../a", "a/../../b", "/etc/passwd", "a//b", "a\\b", "C:/a", "a/..", "a/.. /b", "a/. /b", "...", "a/ /b", "a\0b", "a\nb"] {
        assert!(orbweave_backup::bundle::validate_name(name).is_err(), "{name:?}");
    }
    assert!(orbweave_backup::bundle::validate_name("website-data/s_1/.hidden/a..b/c.").is_ok());
}

#[test]
fn a_bundle_that_claims_huge_sizes_is_summed_without_overflow() {
    let entry = |name: &str| EntryInfo { name: name.into(), kind: EntryKind::State, size: u64::MAX, digest: String::new() };
    let manifest = Manifest {
        format: MANIFEST_FORMAT,
        app_version: String::new(),
        created_ms: 0,
        os: String::new(),
        compression: None,
        sealing: None,
        entries: vec![entry("a"), entry("b")],
    };
    assert_eq!(manifest.total_size(), u64::MAX);
}

#[test]
fn a_small_bundle_cannot_unpack_a_huge_file_into_memory() {
    let folder = Folder::new("bomb");
    let source = folder.join("spaces");
    std::fs::File::create(&source).unwrap().set_len(257 << 20).unwrap();
    let bundle = folder.join("bomb.owbk");
    let entries = [PlannedEntry::file("settings.json", EntryKind::Settings, &source)];
    write_bundle(&bundle, &entries, &WriteOptions { compress: true, password: None }).unwrap();
    assert!(std::fs::metadata(&bundle).unwrap().len() < 1 << 20);
    let error = orbweave_backup::restore::restore(&bundle, None, &folder.join("staging")).unwrap_err();
    assert!(matches!(&error, Error::Format(text) if text.contains("too large")), "{error}");
}

#[test]
fn hostile_shared_folders_are_listed_without_a_crash() {
    let folder = Folder::new("devices");
    let mine = Device { id: "d0000000000000001".into(), os: "linux".into() };
    let shared = DeviceFolder::new(&folder.0, mine);
    let theirs = shared.backups_dir("d0000000000000002");
    std::fs::create_dir_all(&theirs).unwrap();
    let good = br#"[{"name":"orbweave-20260102T030405.678Z.owbk","created_ms":1,"size":2,"sha256":"00"},{"name":"../../x","created_ms":1,"size":2,"sha256":""}]"#;
    let mut rng = Rng::new(0xdead);
    let pieces: &[&[u8]] = &["\u{65e5}".as_bytes(), b"..", b"/", b"\\", b"-9223372036854775808", b"\0", b"[[["];
    for _ in 0..rounds(200) {
        std::fs::write(theirs.join(folder::INDEX_FILE), mutate(&mut rng, good, pieces)).unwrap();
        for (_, bundle) in shared.list_all().unwrap() {
            assert!(!bundle.name.contains(['/', '\\']), "{}", bundle.name);
        }
    }
    assert!(shared.download("../../x", &folder.join("out")).is_err());
}

#[test]
fn hostile_targets_and_release_notes_are_refused() {
    for repo in ["-x/y", "a/..", "a/.", "a/b/c", "a b/c", "a/b;c", "a", "/", "a/\u{e9}"] {
        assert!(Target::parse(&format!("github:{repo}")).is_err(), "{repo}");
    }
    let good = github::release_notes("orbweave-20260102T030405.678Z.owbk", "d0000000000000001", 5, &"ab".repeat(32));
    assert_eq!(github::notes_sha256(&good), Some("ab".repeat(32)));
    let mut rng = Rng::new(0x9e7);
    let pieces: &[&[u8]] = &["\u{65e5}".as_bytes(), b"\n", b"sha256: ", b"zz", b"\0"];
    for _ in 0..rounds(5_000) {
        let notes = String::from_utf8_lossy(&mutate(&mut rng, good.as_bytes(), pieces)).into_owned();
        if let Some(hex) = github::notes_sha256(&notes) {
            assert!(hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
        }
    }
}
