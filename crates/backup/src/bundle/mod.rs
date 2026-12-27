pub mod digest;
pub mod manifest;

pub use digest::{Digest, chunked_sha256};
pub use manifest::{EntryInfo, EntryKind, MANIFEST_FORMAT, Manifest, validate_name};

use crate::error::{Error, Result};
use orbweave_sys::compress::{self, Decoder, Encoder};
use orbweave_sys::crypto::{self, SealWriter};
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

pub const MAGIC: [u8; 4] = *b"OWBK";
pub const VERSION: u8 = 1;
pub const HEADER_LEN: usize = 8;
pub const EXTENSION: &str = "owbk";
pub const FROM_NEWER: &str = "it was made by a newer orbweave; update this one, then try again";
const FLAG_COMPRESSED: u8 = 1;
const FLAG_SEALED: u8 = 2;
const END_MARKER: [u8; 4] = *b"OWBE";
const MAX_MANIFEST_LEN: u32 = 16 << 20;
const COPY_CHUNK: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BundleHeader {
    pub version: u8,
    pub compressed: bool,
    pub sealed: bool,
}

impl BundleHeader {
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut flags = 0;
        if self.compressed {
            flags |= FLAG_COMPRESSED;
        }
        if self.sealed {
            flags |= FLAG_SEALED;
        }
        [MAGIC[0], MAGIC[1], MAGIC[2], MAGIC[3], self.version, flags, 0, 0]
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < HEADER_LEN || bytes[..4] != MAGIC {
            return Err(Error::Format("not an orbweave backup bundle".into()));
        }
        if bytes[4] != VERSION {
            return Err(Error::Unsupported(FROM_NEWER.into()));
        }
        let flags = bytes[5];
        if flags & !(FLAG_COMPRESSED | FLAG_SEALED) != 0 {
            return Err(Error::Unsupported(FROM_NEWER.into()));
        }
        Ok(BundleHeader { version: bytes[4], compressed: flags & FLAG_COMPRESSED != 0, sealed: flags & FLAG_SEALED != 0 })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Bytes(Vec<u8>),
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedEntry {
    pub name: String,
    pub kind: EntryKind,
    pub source: Source,
}

impl PlannedEntry {
    pub fn bytes(name: impl Into<String>, kind: EntryKind, bytes: Vec<u8>) -> Self {
        PlannedEntry { name: name.into(), kind, source: Source::Bytes(bytes) }
    }

    pub fn file(name: impl Into<String>, kind: EntryKind, path: impl Into<PathBuf>) -> Self {
        PlannedEntry { name: name.into(), kind, source: Source::File(path.into()) }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WriteOptions {
    pub compress: bool,
    pub password: Option<String>,
}

enum Sink {
    Plain(BufWriter<File>),
    Compressed(Encoder<BufWriter<File>>),
    Sealed(SealWriter<BufWriter<File>>),
    Both(Encoder<SealWriter<BufWriter<File>>>),
}

impl Sink {
    fn new(file: BufWriter<File>, options: &WriteOptions) -> Result<Self> {
        Ok(match (options.compress, options.password.as_deref()) {
            (false, None) => Sink::Plain(file),
            (true, None) => Sink::Compressed(Encoder::new(file)?),
            (false, Some(pw)) => Sink::Sealed(crypto::seal_writer(file, pw)?),
            (true, Some(pw)) => Sink::Both(Encoder::new(crypto::seal_writer(file, pw)?)?),
        })
    }

    fn finish(self) -> Result<File> {
        let buffered = match self {
            Sink::Plain(f) => f,
            Sink::Compressed(e) => e.finish()?,
            Sink::Sealed(s) => s.finish()?,
            Sink::Both(e) => e.finish()?.finish()?,
        };
        buffered.into_inner().map_err(|e| Error::Io(e.into_error()))
    }
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Sink::Plain(w) => w.write(buf),
            Sink::Compressed(w) => w.write(buf),
            Sink::Sealed(w) => w.write(buf),
            Sink::Both(w) => w.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Sink::Plain(w) => w.flush(),
            Sink::Compressed(w) => w.flush(),
            Sink::Sealed(w) => w.flush(),
            Sink::Both(w) => w.flush(),
        }
    }
}

fn measure(source: &Source) -> Result<(u64, String)> {
    match source {
        Source::Bytes(b) => Ok((b.len() as u64, chunked_sha256(b))),
        Source::File(path) => {
            let mut file = File::open(path)?;
            let mut digest = Digest::new();
            let mut buf = vec![0u8; COPY_CHUNK];
            let mut size = 0u64;
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                size += n as u64;
                digest.update(&buf[..n]);
            }
            Ok((size, digest.finish()))
        }
    }
}

fn copy_entry(source: &Source, info: &EntryInfo, sink: &mut Sink) -> Result<()> {
    match source {
        Source::Bytes(b) => sink.write_all(b)?,
        Source::File(path) => {
            let mut file = File::open(path)?;
            let mut digest = Digest::new();
            let mut buf = vec![0u8; COPY_CHUNK];
            let mut written = 0u64;
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                written += n as u64;
                if written > info.size {
                    return Err(Error::Format(format!("{} grew while it was being backed up", path.display())));
                }
                digest.update(&buf[..n]);
                sink.write_all(&buf[..n])?;
            }
            if written != info.size || digest.finish() != info.digest {
                return Err(Error::Format(format!("{} changed while it was being backed up", path.display())));
            }
        }
    }
    Ok(())
}

fn partial_path(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "bundle".into());
    path.with_file_name(format!(".{name}.partial"))
}

pub fn write_bundle(path: &Path, entries: &[PlannedEntry], options: &WriteOptions) -> Result<Manifest> {
    if options.password.as_deref() == Some("") {
        return Err(Error::Crypto(crypto::CryptoError::EmptyPassword));
    }
    let mut seen = HashSet::new();
    let mut infos = Vec::with_capacity(entries.len());
    for entry in entries {
        validate_name(&entry.name).map_err(Error::Format)?;
        if !seen.insert(entry.name.as_str()) {
            return Err(Error::Format(format!("duplicate entry {}", entry.name)));
        }
        let (size, digest) = measure(&entry.source)?;
        infos.push(EntryInfo { name: entry.name.clone(), kind: entry.kind, size, digest });
    }
    let manifest = Manifest {
        format: MANIFEST_FORMAT,
        app_version: env!("CARGO_PKG_VERSION").into(),
        created_ms: orbweave_sys::now_ms(),
        os: manifest::current_os().into(),
        compression: options.compress.then(|| compress::Algorithm::native().name().to_owned()),
        sealing: options.password.as_ref().map(|_| crypto::Algorithm::native().id().to_owned()),
        entries: infos,
    };
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let partial = partial_path(path);
    let result = write_to(&partial, &manifest, entries, options);
    match result.and_then(|()| Ok(orbweave_sys::fsx::replace(&partial, path)?)) {
        Ok(()) => Ok(manifest),
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            Err(e)
        }
    }
}

fn write_to(partial: &Path, manifest: &Manifest, entries: &[PlannedEntry], options: &WriteOptions) -> Result<()> {
    match std::fs::remove_file(partial) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let mut file = BufWriter::new(orbweave_sys::paths::create_private(partial)?);
    let header = BundleHeader { version: VERSION, compressed: options.compress, sealed: options.password.is_some() };
    file.write_all(&header.encode())?;
    let mut sink = Sink::new(file, options)?;
    let json = serde_json::to_vec(manifest)?;
    let len =
        u32::try_from(json.len()).ok().filter(|l| *l <= MAX_MANIFEST_LEN).ok_or_else(|| Error::Format("manifest is too large".into()))?;
    sink.write_all(&len.to_le_bytes())?;
    sink.write_all(&json)?;
    for (entry, info) in entries.iter().zip(&manifest.entries) {
        copy_entry(&entry.source, info, &mut sink)?;
    }
    sink.write_all(&END_MARKER)?;
    let file = sink.finish()?;
    file.sync_all()?;
    Ok(())
}

pub fn read_header(path: &Path) -> Result<BundleHeader> {
    let mut file = File::open(path)?;
    let mut bytes = [0u8; HEADER_LEN];
    file.read_exact(&mut bytes).map_err(|_| Error::Format("file is too short to be a bundle".into()))?;
    BundleHeader::decode(&bytes)
}

struct Hashing<'a> {
    inner: io::Take<&'a mut dyn Read>,
    digest: Digest,
    count: u64,
}

impl Read for Hashing<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.digest.update(&buf[..n]);
        self.count += n as u64;
        Ok(n)
    }
}

pub struct BundleReader {
    header: BundleHeader,
    manifest: Manifest,
    source: Box<dyn Read>,
}

pub fn open_bundle(path: &Path, password: Option<&str>) -> Result<BundleReader> {
    let mut file = BufReader::new(File::open(path)?);
    let mut bytes = [0u8; HEADER_LEN];
    file.read_exact(&mut bytes).map_err(|_| Error::Format("file is too short to be a bundle".into()))?;
    let header = BundleHeader::decode(&bytes)?;
    let mut source: Box<dyn Read> = if header.sealed {
        let password = password.filter(|p| !p.is_empty()).ok_or(Error::PasswordRequired)?;
        Box::new(crypto::open_reader(file, password)?)
    } else {
        Box::new(file)
    };
    if header.compressed {
        source = Box::new(Decoder::new(source)?);
    }
    let mut len = [0u8; 4];
    source.read_exact(&mut len).map_err(|e| truncated_or(e, "manifest length"))?;
    let len = u32::from_le_bytes(len);
    if len > MAX_MANIFEST_LEN {
        return Err(Error::Format("manifest is too large".into()));
    }
    let mut json = vec![0u8; len as usize];
    source.read_exact(&mut json).map_err(|e| truncated_or(e, "manifest"))?;
    let raw: serde_json::Value = serde_json::from_slice(&json)?;
    if raw["format"].as_u64().is_some_and(|format| format > u64::from(MANIFEST_FORMAT)) {
        return Err(Error::Unsupported(FROM_NEWER.into()));
    }
    let newer = made_by_newer(raw["app_version"].as_str().unwrap_or_default());
    let manifest: Manifest = match serde_json::from_value(raw) {
        Ok(manifest) => manifest,
        Err(_) if newer => return Err(Error::Unsupported(FROM_NEWER.into())),
        Err(error) => return Err(error.into()),
    };
    let mut seen = HashSet::new();
    for entry in &manifest.entries {
        validate_name(&entry.name).map_err(Error::Format)?;
        if !seen.insert(entry.name.as_str()) {
            return Err(Error::Format(format!("duplicate entry {}", entry.name)));
        }
    }
    Ok(BundleReader { header, manifest, source })
}

pub fn made_by_newer(app_version: &str) -> bool {
    let parts = |version: &str| version.split('.').map(|part| part.parse::<u64>().ok()).collect::<Option<Vec<u64>>>();
    parts(app_version).zip(parts(env!("CARGO_PKG_VERSION"))).is_some_and(|(theirs, ours)| theirs > ours)
}

fn truncated_or(e: io::Error, what: &str) -> Error {
    if e.kind() == io::ErrorKind::UnexpectedEof { Error::Format(format!("bundle ends before the {what}")) } else { Error::from(e) }
}

impl BundleReader {
    pub fn header(&self) -> BundleHeader {
        self.header
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn read_entries(mut self, mut visit: impl FnMut(&EntryInfo, &mut dyn Read) -> Result<()>) -> Result<Manifest> {
        let entries = self.manifest.entries.clone();
        for info in &entries {
            let source: &mut dyn Read = &mut self.source;
            let mut reader = Hashing { inner: source.take(info.size), digest: Digest::new(), count: 0 };
            visit(info, &mut reader)?;
            io::copy(&mut reader, &mut io::sink()).map_err(|e| truncated_or(e, "end of an entry"))?;
            if reader.count != info.size {
                return Err(Error::Format(format!("bundle ends inside entry {}", info.name)));
            }
            if reader.digest.finish() != info.digest {
                return Err(Error::Format(format!("entry {} is damaged", info.name)));
            }
        }
        let mut marker = [0u8; 4];
        self.source.read_exact(&mut marker).map_err(|e| truncated_or(e, "end marker"))?;
        if marker != END_MARKER {
            return Err(Error::Format("bundle end marker is missing".into()));
        }
        Ok(self.manifest)
    }

    pub fn verify(self) -> Result<Manifest> {
        self.read_entries(|_, _| Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ow-bundle-{tag}-{}", orbweave_sys::random_u64()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_entries(dir: &Path) -> Vec<PlannedEntry> {
        let big: Vec<u8> = (0..1_500_000u32).map(|i| (i % 7) as u8).collect();
        let file = dir.join("data.bin");
        std::fs::write(&file, &big).unwrap();
        vec![
            PlannedEntry::bytes("settings.json", EntryKind::Settings, br#"{"a":1}"#.to_vec()),
            PlannedEntry::bytes("history.json", EntryKind::History, Vec::new()),
            PlannedEntry::file("website-data/s_1/IndexedDB/data.bin", EntryKind::WebsiteData, file),
        ]
    }

    fn collect(reader: BundleReader) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        reader
            .read_entries(|info, r| {
                let mut buf = Vec::new();
                r.read_to_end(&mut buf)?;
                out.push((info.name.clone(), buf));
                Ok(())
            })
            .unwrap();
        out
    }

    #[test]
    fn header_round_trips_and_rejects_unknown() {
        let h = BundleHeader { version: VERSION, compressed: true, sealed: false };
        assert_eq!(BundleHeader::decode(&h.encode()).unwrap(), h);
        assert!(matches!(BundleHeader::decode(b"OWBK\x02\x00\x00\x00"), Err(Error::Unsupported(_))));
        assert!(matches!(BundleHeader::decode(b"OWBK\x01\x80\x00\x00"), Err(Error::Unsupported(_))));
        assert!(matches!(BundleHeader::decode(b"ZIP!\x01\x00\x00\x00"), Err(Error::Format(_))));
    }

    #[test]
    fn every_layer_combination_round_trips() {
        let dir = temp_dir("layers");
        let entries = sample_entries(&dir);
        for (compress, password) in [(false, None), (true, None), (false, Some("pw-1")), (true, Some("pw-2"))] {
            let path = dir.join(format!("b-{compress}-{}.owbk", password.is_some()));
            let options = WriteOptions { compress, password: password.map(str::to_owned) };
            let manifest = write_bundle(&path, &entries, &options).unwrap();
            assert_eq!(manifest.entries.len(), 3);
            assert_eq!(manifest.compression.is_some(), compress);
            assert_eq!(manifest.sealing.is_some(), password.is_some());
            let header = read_header(&path).unwrap();
            assert_eq!((header.compressed, header.sealed), (compress, password.is_some()));
            let reader = open_bundle(&path, password).unwrap();
            assert_eq!(reader.manifest(), &manifest);
            let got = collect(reader);
            assert_eq!(got[0], ("settings.json".to_string(), br#"{"a":1}"#.to_vec()));
            assert_eq!(got[1].1, Vec::<u8>::new());
            assert_eq!(got[2].1.len(), 1_500_000);
            assert!(!dir.join(format!(".b-{compress}-{}.owbk.partial", password.is_some())).exists());
        }
        let plain = std::fs::metadata(dir.join("b-false-false.owbk")).unwrap().len();
        let packed = std::fs::metadata(dir.join("b-true-false.owbk")).unwrap().len();
        assert!(packed * 10 < plain);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_bundle_is_for_the_owner_and_a_failed_one_leaves_nothing() {
        let dir = temp_dir("private");
        let (path, taken) = (dir.join("b.owbk"), dir.join("taken.owbk"));
        std::fs::write(partial_path(&path), "left by a crash").unwrap();
        write_bundle(&path, &sample_entries(&dir), &WriteOptions::default()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::create_dir_all(taken.join("folder")).unwrap();
        assert!(write_bundle(&taken, &sample_entries(&dir), &WriteOptions::default()).is_err());
        assert!(!partial_path(&taken).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sealed_bundle_needs_the_right_password() {
        let dir = temp_dir("pw");
        let path = dir.join("s.owbk");
        write_bundle(&path, &sample_entries(&dir), &WriteOptions { compress: true, password: Some("right".into()) }).unwrap();
        assert!(matches!(open_bundle(&path, None), Err(Error::PasswordRequired)));
        assert!(matches!(open_bundle(&path, Some("wrong")), Err(Error::Crypto(crypto::CryptoError::WrongPassword))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn damage_and_truncation_are_detected() {
        let dir = temp_dir("damage");
        let path = dir.join("p.owbk");
        write_bundle(&path, &sample_entries(&dir), &WriteOptions::default()).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let mut flipped = bytes.clone();
        let at = bytes.len() - 100;
        flipped[at] ^= 1;
        std::fs::write(&path, &flipped).unwrap();
        assert!(matches!(open_bundle(&path, None).unwrap().verify(), Err(Error::Format(_))));
        std::fs::write(&path, &bytes[..bytes.len() - 2]).unwrap();
        assert!(matches!(open_bundle(&path, None).unwrap().verify(), Err(Error::Format(_))));
        std::fs::write(&path, &bytes[..20]).unwrap();
        assert!(open_bundle(&path, None).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn writer_rejects_bad_and_duplicate_names() {
        let dir = temp_dir("names");
        let path = dir.join("n.owbk");
        let dup = vec![PlannedEntry::bytes("a.json", EntryKind::State, vec![]), PlannedEntry::bytes("a.json", EntryKind::State, vec![])];
        assert!(write_bundle(&path, &dup, &WriteOptions::default()).is_err());
        let bad = vec![PlannedEntry::bytes("../a.json", EntryKind::State, vec![])];
        assert!(write_bundle(&path, &bad, &WriteOptions::default()).is_err());
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
