use orbweave_sys::crypto::{CryptoError, aes_cbc_decrypt, aes_cbc_encrypt, rc4};
use orbweave_sys::hash::{md5, sha256, sha384, sha512};

use super::document::Document;
use super::object::{Dict, Object};
use crate::slices::env::PdfRefusal;

const PADDING: [u8; 32] = [
    0x28, 0xbf, 0x4e, 0x5e, 0x4e, 0x75, 0x8a, 0x41, 0x64, 0x00, 0x4e, 0x56, 0xff, 0xfa, 0x01, 0x08, 0x2e, 0x2e, 0x00, 0xb6, 0xd0, 0x68,
    0x3e, 0x80, 0x2f, 0x0c, 0xa9, 0xfe, 0x64, 0x53, 0x69, 0x7a,
];
const BLOCK: usize = 16;
const EXTRA_HASHES: usize = 50;
const EXTRA_PASSES: u8 = 19;
const HARDENED_ROUNDS: usize = 64;
const HARDENED_COPIES: usize = 64;
const TEXT_WORK: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    Plain,
    Rc4,
    Aes128,
    Aes256,
}

#[derive(Debug)]
pub(super) struct Lock {
    key: Vec<u8>,
    streams: Method,
    strings: Method,
    named: Vec<(Vec<u8>, Method)>,
}

struct Handler<'h> {
    revision: i64,
    owner: &'h [u8],
    user: &'h [u8],
    sealed_key: &'h [u8],
    permissions: u32,
    id: &'h [u8],
    metadata: bool,
}

fn unknown(_: CryptoError) -> PdfRefusal {
    PdfRefusal::UnknownEncryption
}

fn hardened_hash(salt: &[u8]) -> Result<[u8; 32], CryptoError> {
    let mut hash = sha256(salt).to_vec();
    let mut round = 0;
    let mut last = 0;
    while round < HARDENED_ROUNDS || round < usize::from(last) + 32 {
        let mut block = hash.repeat(HARDENED_COPIES);
        let iv = std::array::from_fn(|index| hash[BLOCK + index]);
        aes_cbc_encrypt(&hash[..BLOCK], &iv, &mut block)?;
        hash = match block[..BLOCK].iter().map(|byte| u32::from(*byte)).sum::<u32>() % 3 {
            0 => sha256(&block).to_vec(),
            1 => sha384(&block).to_vec(),
            _ => sha512(&block).to_vec(),
        };
        last = block.last().copied().unwrap_or(0);
        round += 1;
    }
    Ok(std::array::from_fn(|index| hash[index]))
}

impl Handler<'_> {
    fn legacy_key(&self, length: usize) -> Vec<u8> {
        let mut source = [&PADDING, self.owner, &self.permissions.to_le_bytes(), self.id].concat();
        if self.revision >= 4 && !self.metadata {
            source.extend([0xff; 4]);
        }
        let mut key = md5(&source);
        if self.revision >= 3 {
            for _ in 0..EXTRA_HASHES {
                key = md5(&key[..length]);
            }
        }
        key[..length].to_vec()
    }

    fn accepts_legacy(&self, key: &[u8]) -> Result<bool, CryptoError> {
        if self.revision < 3 {
            let mut check = PADDING;
            rc4(key, &mut check)?;
            return Ok(self.user.starts_with(&check));
        }
        let mut check = md5(&[&PADDING, self.id].concat());
        for pass in 0..=EXTRA_PASSES {
            let turned: Vec<u8> = key.iter().map(|byte| byte ^ pass).collect();
            rc4(&turned, &mut check)?;
        }
        Ok(self.user.starts_with(&check))
    }

    fn modern_key(&self) -> Result<Option<Vec<u8>>, CryptoError> {
        let hash = |salt: &[u8]| if self.revision == 5 { Ok(sha256(salt)) } else { hardened_hash(salt) };
        let (Some(check), Some(first), Some(second), Some(sealed)) =
            (self.user.get(..32), self.user.get(32..40), self.user.get(40..48), self.sealed_key.get(..32))
        else {
            return Ok(None);
        };
        if hash(first)? != check {
            return Ok(None);
        }
        let mut key = sealed.to_vec();
        aes_cbc_decrypt(&hash(second)?, &[0; BLOCK], &mut key)?;
        Ok(Some(key))
    }
}

impl Lock {
    pub(super) fn open(document: &Document<'_>, dict: &Dict, id: &[u8]) -> Result<Self, PdfRefusal> {
        let int = |key: &[u8]| document.get(dict, key).int();
        let bytes = |key: &[u8]| document.get(dict, key).text().unwrap_or_default().to_vec();
        if document.get(dict, b"Filter").name() != Some(b"Standard") {
            return Err(PdfRefusal::UnknownEncryption);
        }
        let revision = int(b"R").unwrap_or(0);
        let (length, method) = match (int(b"V"), revision) {
            (Some(1), 2 | 3) => (5, Some(Method::Rc4)),
            (Some(2), 2 | 3) => (document.get(dict, b"Length").index().unwrap_or(40) / 8, Some(Method::Rc4)),
            (Some(4), 4) => (16, None),
            (Some(5), 5 | 6) => (32, None),
            _ => return Err(PdfRefusal::UnknownEncryption),
        };
        if !(5..=16).contains(&length) && length != 32 {
            return Err(PdfRefusal::UnknownEncryption);
        }
        let (owner, user, sealed_key) = (bytes(b"O"), bytes(b"U"), bytes(b"UE"));
        let handler = Handler {
            revision,
            owner: &owner[..owner.len().min(32)],
            user: &user,
            sealed_key: &sealed_key,
            permissions: int(b"P").unwrap_or(0) as u32,
            id,
            metadata: *document.get(dict, b"EncryptMetadata") != Object::Bool(false),
        };
        let key = if revision >= 5 {
            handler.modern_key().map_err(unknown)?
        } else {
            let key = handler.legacy_key(length);
            handler.accepts_legacy(&key).map_err(unknown)?.then_some(key)
        };
        let key = key.ok_or(PdfRefusal::NeedsPassword)?;
        if let Some(method) = method {
            return Ok(Self { key, streams: method, strings: method, named: Vec::new() });
        }
        let named = named_filters(document, dict, length);
        let chosen = |key: &[u8]| method_of(&named, document.get(dict, key).name());
        let (streams, strings) = (chosen(b"StmF")?, chosen(b"StrF")?);
        Ok(Self { key, streams, strings, named })
    }

    fn object_key(&self, method: Method, owner: (u32, u32)) -> Vec<u8> {
        if method == Method::Aes256 {
            return self.key.clone();
        }
        let salt: &[u8] = if method == Method::Aes128 { b"sAlT" } else { b"" };
        let source = [&self.key, &owner.0.to_le_bytes()[..3], &owner.1.to_le_bytes()[..2], salt].concat();
        md5(&source)[..(self.key.len() + 5).min(16)].to_vec()
    }

    fn unseal(&self, method: Method, owner: (u32, u32), data: &mut Vec<u8>) -> Option<()> {
        if method == Method::Plain || data.is_empty() {
            return Some(());
        }
        let key = self.object_key(method, owner);
        if method == Method::Rc4 {
            return rc4(&key, data).ok();
        }
        let Some((iv, body)) = data.split_first_chunk_mut::<BLOCK>() else {
            data.clear();
            return Some(());
        };
        let whole = body.len() / BLOCK * BLOCK;
        aes_cbc_decrypt(&key, iv, &mut body[..whole]).ok()?;
        data.truncate(BLOCK + whole);
        data.drain(..BLOCK);
        if let Some(padding) = data.last().map(|byte| usize::from(*byte)).filter(|padding| (1..=BLOCK).contains(padding)) {
            data.truncate(data.len() - padding);
        }
        Some(())
    }

    pub(super) fn stream(&self, filter: Option<&[u8]>, owner: (u32, u32), data: &mut Vec<u8>) -> Option<()> {
        let method = match filter {
            Some(name) => method_of(&self.named, Some(name)).ok()?,
            None => self.streams,
        };
        self.unseal(method, owner, data)
    }

    #[cfg(test)]
    pub(super) fn seal(&self, stream: bool, number: u32, data: &[u8]) -> Vec<u8> {
        let method = if stream { self.streams } else { self.strings };
        let key = self.object_key(method, (number, 0));
        let mut sealed = data.to_vec();
        match method {
            Method::Plain => {}
            Method::Rc4 => rc4(&key, &mut sealed).expect("RC4"),
            _ => {
                let padding = BLOCK - data.len() % BLOCK;
                sealed.resize(data.len() + padding, padding as u8);
                let iv = [number as u8; BLOCK];
                aes_cbc_encrypt(&key, &iv, &mut sealed).expect("AES");
                sealed.splice(0..0, iv);
            }
        }
        sealed
    }

    pub(super) fn strings(&self, document: &Document<'_>, owner: (u32, u32), object: &mut Object) {
        match object {
            Object::Text(text) => {
                if !document.budget.spend(TEXT_WORK + text.len()) || self.unseal(self.strings, owner, text).is_none() {
                    text.clear();
                }
            }
            Object::Array(items) => items.iter_mut().for_each(|item| self.strings(document, owner, item)),
            Object::Dict(dict) => dict.0.iter_mut().for_each(|(_, value)| self.strings(document, owner, value)),
            Object::Stream(stream) => stream.dict.0.iter_mut().for_each(|(_, value)| self.strings(document, owner, value)),
            _ => {}
        }
    }
}

fn method_of(named: &[(Vec<u8>, Method)], name: Option<&[u8]>) -> Result<Method, PdfRefusal> {
    match name {
        None | Some(b"Identity") => Ok(Method::Plain),
        Some(name) => named.iter().find(|(own, _)| own == name).map(|(_, method)| *method).ok_or(PdfRefusal::UnknownEncryption),
    }
}

fn named_filters(document: &Document<'_>, dict: &Dict, length: usize) -> Vec<(Vec<u8>, Method)> {
    let filters = document.get(dict, b"CF");
    let mut named = Vec::new();
    for (name, filter) in filters.dict().map(|filters| filters.0.as_slice()).unwrap_or_default() {
        let filter = document.resolve(filter);
        let Some(filter) = filter.dict() else { continue };
        let method = match (document.get(filter, b"CFM").name(), length) {
            (None | Some(b"None"), _) => Method::Plain,
            (Some(b"V2"), 16) => Method::Rc4,
            (Some(b"AESV2"), 16) => Method::Aes128,
            (Some(b"AESV3"), 32) => Method::Aes256,
            _ => continue,
        };
        named.push((name.clone(), method));
    }
    named
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::budget::Budget;
    use super::super::testing::{Builder, FONT, LOCKS, lock_trailer, replace, sample, stream};
    use super::super::tests::read;
    use super::*;

    const HIDDEN: [&str; 6] = [
        "a0136efe658b5ff35fab3fc0be54dfa88c479306402070d5a14b9169ded601daf8",
        "82bcacd879bbefec863ee9b0ca6150f43658c19fa828e93265b1f2f2e937e8aafe",
        "82bcacd879bbefec863ee9b0ca6150f43658c19fa828e93265b1f2f2e937e8aafe",
        "e371490d261a4887b84b7ca688c76db4f3bfb4bb1931e78cdfbd2530c472c89b260cbd229c4ad2ad38e9ce0ec2dfb8fb94b869d3a895aa29111150055ce1731a",
        "11baaed2671a63cb11356fe2dc9ae60c08229890eb606769efa523f3607ffbd3e10980feea69e45e308b13870887d1b48f65aaa6a0ef0a3cbdb96198c15d3e7b",
        "5b809d1d67ed2fa2476c57c01a817ac92561a5bbf25eeb2e9e2a4f4331145088ceae0f66ee9d059abf91528462f2a12de956998ed46b927002eb779d09d4f969",
    ];

    fn refused(data: &[u8]) -> Option<PdfRefusal> {
        Document::open(data, &Budget::new(Duration::from_secs(60))).err()
    }

    fn foreign(index: usize) -> Vec<u8> {
        let sealed: Vec<u8> = HIDDEN[index]
            .as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).expect("hex"), 16).expect("hex"))
            .collect();
        let mut builder = Builder::default();
        let root = builder.object("<< /Type /Catalog /Pages 2 0 R >>".into());
        builder.object("<< /Type /Pages /Kids [5 0 R] >>".into());
        builder.object(FONT.into());
        builder.object(stream("", &sealed));
        builder.object("<< /Type /Page /Resources << /Font << /F1 3 0 R >> >> /Contents 4 0 R >>".into());
        builder.classic(root, &lock_trailer(LOCKS[index]))
    }

    #[test]
    fn files_locked_by_another_program_open_with_an_empty_password() {
        for index in 0..LOCKS.len() {
            assert_eq!(read(&foreign(index)).as_deref(), Some("Hidden words"), "{index}");
        }
    }

    #[test]
    fn a_real_password_is_named_as_the_reason() {
        for index in 0..LOCKS.len() {
            let changed =
                if index == 5 { replace(&foreign(5), b"/U <d490", b"/U <d491") } else { replace(&foreign(index), b"/P -4", b"/P -8") };
            assert_eq!(refused(&changed), Some(PdfRefusal::NeedsPassword), "{index}");
        }
    }

    #[test]
    fn unknown_locks_are_named_as_the_reason() {
        for (from, to) in [
            ("/Filter /Standard", "/Filter /Other"),
            ("/V 4", "/V 3"),
            ("/R 4", "/R 9"),
            ("/V 4", "/V 5"),
            ("/StmF /StdCF", "/StmF /Absent"),
            ("/AESV2", "/AESV9"),
            ("/Encrypt <<", "/Encrypt 7 /Else <<"),
            ("/Encrypt <<", "/Encrypt 99 0 R /Else <<"),
        ] {
            let changed = replace(&foreign(3), from.as_bytes(), to.as_bytes());
            assert_eq!(refused(&changed), Some(PdfRefusal::UnknownEncryption), "{to}");
        }
        for length in ["0", "8", "136", "99999999999"] {
            let changed = replace(&foreign(1), b"/Length 128", format!("/Length {length}").as_bytes());
            assert_eq!(refused(&changed), Some(PdfRefusal::UnknownEncryption), "{length}");
        }
    }

    #[test]
    fn every_form_of_a_locked_file_opens() {
        for lock in LOCKS {
            let (mut builder, root) = sample(&["First page", "Second page"]);
            let trailer = builder.lock(lock);
            let classic = builder.classic(root, &trailer);
            for data in [replace(&classic, b"startxref", b"startxxxx"), classic, builder.modern(root, &trailer)] {
                assert_eq!(read(&data).as_deref(), Some("First page\n\nSecond page"), "{lock}");
            }
            let modern = replace(&builder.modern(root, &trailer), b"startxref", b"startxxxx");
            assert_eq!(read(&modern).as_deref(), Some("First page\n\nSecond page"), "{lock}");
        }
    }

    #[test]
    fn streams_choose_their_own_filter() {
        let show = b"BT /F1 12 Tf (Plain words) Tj ET";
        for (dict, plain) in [
            ("/Filter /Crypt", true),
            ("/Filter [/Crypt] /DecodeParms [<< /Name /Identity >>]", true),
            ("/Filter [/Crypt] /DecodeParms [<< /Name /StdCF >>]", false),
        ] {
            let (mut builder, root) = sample(&[""]);
            let trailer = builder.lock(LOCKS[3]);
            let mark = b"@".repeat(show.len());
            builder.set(5, stream(dict, if plain { &mark } else { show }));
            let data = builder.classic(root, &trailer);
            let data = if plain { with_plain_stream(&data, dict, show) } else { data };
            assert_eq!(read(&data).as_deref(), Some("Plain words"), "{dict}");
        }
        let (builder, root) = sample(&["Open words"]);
        let open = LOCKS[3].replace("/StmF /StdCF", "/StmF /Identity");
        assert_eq!(read(&builder.classic(root, &lock_trailer(&open))).as_deref(), Some("Open words"));
    }

    fn with_plain_stream(data: &[u8], dict: &str, plain: &[u8]) -> Vec<u8> {
        let at = super::super::document::find(data, dict.as_bytes(), 0).expect("the stream");
        let start = super::super::document::find(data, b"stream\n", at).expect("the stream") + 7;
        let end = super::super::document::find(data, b"\nendstream", start).expect("the end");
        let padded = [plain, &b" ".repeat(end - start - plain.len())].concat();
        [&data[..start], &padded, &data[end..]].concat()
    }
}
