use super::{CryptoError, FRAMED_MAGIC};
use std::io::{self, Read, Write};

pub const VERSION: u8 = 1;
pub const CIPHER_AES_256_GCM: u8 = 1;
pub const KDF_PBKDF2_SHA256: u8 = 1;
#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub const DEFAULT_ITERATIONS: u32 = 600_000;
#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub const DEFAULT_CHUNK: u32 = 1 << 20;
pub const SALT_LEN: usize = 16;
pub const NONCE_PREFIX_LEN: usize = 7;
pub const TAG_LEN: usize = 16;
pub const HEADER_LEN: usize = 4 + 4 + 4 + 4 + SALT_LEN + NONCE_PREFIX_LEN;
const MIN_ITERATIONS: u32 = 1;
const MAX_ITERATIONS: u32 = 10_000_000;
const MAX_CHUNK: u32 = 64 << 20;

pub trait Cipher: Sized {
    fn derive(password: &[u8], salt: &[u8; SALT_LEN], iterations: u32) -> Result<Self, CryptoError>;
    fn seal(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> Result<[u8; TAG_LEN], CryptoError>;
    fn open(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; TAG_LEN]) -> Result<(), CryptoError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub iterations: u32,
    pub chunk: u32,
    pub salt: [u8; SALT_LEN],
    pub nonce_prefix: [u8; NONCE_PREFIX_LEN],
}

impl Header {
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[..4].copy_from_slice(&FRAMED_MAGIC);
        out[4] = VERSION;
        out[5] = CIPHER_AES_256_GCM;
        out[6] = KDF_PBKDF2_SHA256;
        out[8..12].copy_from_slice(&self.iterations.to_le_bytes());
        out[12..16].copy_from_slice(&self.chunk.to_le_bytes());
        out[16..16 + SALT_LEN].copy_from_slice(&self.salt);
        out[16 + SALT_LEN..].copy_from_slice(&self.nonce_prefix);
        out
    }

    pub fn decode(bytes: &[u8; HEADER_LEN]) -> Result<Self, CryptoError> {
        if bytes[..4] != FRAMED_MAGIC {
            return Err(CryptoError::Corrupt("bad sealed header magic".into()));
        }
        if bytes[4] != VERSION {
            return Err(CryptoError::Unsupported(format!("sealed format version {}", bytes[4])));
        }
        if bytes[5] != CIPHER_AES_256_GCM || bytes[6] != KDF_PBKDF2_SHA256 {
            return Err(CryptoError::Unsupported(format!("cipher {} with kdf {}", bytes[5], bytes[6])));
        }
        let iterations = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let chunk = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        if !(MIN_ITERATIONS..=MAX_ITERATIONS).contains(&iterations) || chunk == 0 || chunk > MAX_CHUNK {
            return Err(CryptoError::Corrupt("sealed header parameters out of range".into()));
        }
        let mut salt = [0u8; SALT_LEN];
        salt.copy_from_slice(&bytes[16..16 + SALT_LEN]);
        let mut nonce_prefix = [0u8; NONCE_PREFIX_LEN];
        nonce_prefix.copy_from_slice(&bytes[16 + SALT_LEN..]);
        Ok(Header { iterations, chunk, salt, nonce_prefix })
    }
}

fn chunk_nonce(prefix: &[u8; NONCE_PREFIX_LEN], counter: u32, last: bool) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..NONCE_PREFIX_LEN].copy_from_slice(prefix);
    nonce[NONCE_PREFIX_LEN..11].copy_from_slice(&counter.to_be_bytes());
    nonce[11] = u8::from(last);
    nonce
}

pub struct Sealer<W: Write, C: Cipher> {
    inner: W,
    cipher: C,
    header: [u8; HEADER_LEN],
    prefix: [u8; NONCE_PREFIX_LEN],
    counter: u32,
    chunk: usize,
    pending: Vec<u8>,
}

impl<W: Write, C: Cipher> Sealer<W, C> {
    pub fn new(mut inner: W, password: &str, iterations: u32, chunk: u32) -> Result<Self, CryptoError> {
        let mut salt = [0u8; SALT_LEN];
        let mut prefix = [0u8; NONCE_PREFIX_LEN];
        crate::random_bytes(&mut salt);
        crate::random_bytes(&mut prefix);
        let header = Header { iterations, chunk, salt, nonce_prefix: prefix };
        let cipher = C::derive(password.as_bytes(), &salt, iterations)?;
        let encoded = header.encode();
        inner.write_all(&encoded)?;
        Ok(Self { inner, cipher, header: encoded, prefix, counter: 0, chunk: chunk as usize, pending: Vec::new() })
    }

    fn emit(&mut self, len: usize, last: bool) -> Result<(), CryptoError> {
        let mut block: Vec<u8> = self.pending.drain(..len).collect();
        let nonce = chunk_nonce(&self.prefix, self.counter, last);
        let tag = self.cipher.seal(&nonce, &self.header, &mut block)?;
        self.counter = self.counter.checked_add(1).ok_or_else(|| CryptoError::Unsupported("sealed stream too long".into()))?;
        self.inner.write_all(&block)?;
        self.inner.write_all(&tag)?;
        Ok(())
    }

    pub fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(buf);
        while self.pending.len() > self.chunk {
            self.emit(self.chunk, false)?;
        }
        Ok(buf.len())
    }

    pub fn finish(mut self) -> Result<W, CryptoError> {
        let len = self.pending.len();
        self.emit(len, true)?;
        self.inner.flush()?;
        Ok(self.inner)
    }
}

pub struct Opener<R: Read, C: Cipher> {
    inner: R,
    cipher: C,
    header: [u8; HEADER_LEN],
    prefix: [u8; NONCE_PREFIX_LEN],
    counter: u32,
    chunk: usize,
    lookahead: Option<u8>,
    plain: Vec<u8>,
    pos: usize,
    done: bool,
}

fn read_full<R: Read>(reader: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

impl<R: Read, C: Cipher> Opener<R, C> {
    pub fn new(mut inner: R, password: &str) -> Result<Self, CryptoError> {
        let mut encoded = [0u8; HEADER_LEN];
        if read_full(&mut inner, &mut encoded)? != HEADER_LEN {
            return Err(CryptoError::Corrupt("sealed header is truncated".into()));
        }
        let header = Header::decode(&encoded)?;
        let cipher = C::derive(password.as_bytes(), &header.salt, header.iterations)?;
        Ok(Self {
            inner,
            cipher,
            header: encoded,
            prefix: header.nonce_prefix,
            counter: 0,
            chunk: header.chunk as usize,
            lookahead: None,
            plain: Vec::new(),
            pos: 0,
            done: false,
        })
    }

    fn next_chunk(&mut self) -> Result<(), CryptoError> {
        let want = self.chunk + TAG_LEN + 1;
        let mut buf = vec![0u8; want];
        let mut have = 0;
        if let Some(b) = self.lookahead.take() {
            buf[0] = b;
            have = 1;
        }
        have += read_full(&mut self.inner, &mut buf[have..])?;
        let last = have < want;
        if !last {
            self.lookahead = Some(buf[want - 1]);
            have -= 1;
        }
        if have < TAG_LEN {
            return Err(CryptoError::Corrupt("sealed stream is truncated".into()));
        }
        buf.truncate(have);
        let mut tag = [0u8; TAG_LEN];
        tag.copy_from_slice(&buf[have - TAG_LEN..]);
        buf.truncate(have - TAG_LEN);
        let nonce = chunk_nonce(&self.prefix, self.counter, last);
        match self.cipher.open(&nonce, &self.header, &mut buf, &tag) {
            Ok(()) => {}
            Err(CryptoError::WrongPassword) if self.counter > 0 => {
                return Err(CryptoError::Corrupt(format!("chunk {} failed authentication", self.counter)));
            }
            Err(e) => return Err(e),
        }
        self.counter = self.counter.checked_add(1).ok_or_else(|| CryptoError::Corrupt("sealed stream too long".into()))?;
        self.plain = buf;
        self.pos = 0;
        self.done = last;
        Ok(())
    }

    pub fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.pos < self.plain.len() {
                let n = out.len().min(self.plain.len() - self.pos);
                out[..n].copy_from_slice(&self.plain[self.pos..self.pos + n]);
                self.pos += n;
                return Ok(n);
            }
            if self.done {
                return Ok(0);
            }
            self.next_chunk()?;
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Cursor;

    pub struct MixCipher([u8; 32]);

    impl MixCipher {
        fn keystream(&self, nonce: &[u8; 12], block: u64) -> [u8; 32] {
            let mut input = Vec::new();
            input.extend_from_slice(&self.0);
            input.extend_from_slice(nonce);
            input.extend_from_slice(&block.to_le_bytes());
            crate::sha256(&input)
        }

        fn mac(&self, nonce: &[u8; 12], aad: &[u8], data: &[u8]) -> [u8; TAG_LEN] {
            let mut input = Vec::new();
            input.extend_from_slice(&self.0);
            input.extend_from_slice(nonce);
            input.extend_from_slice(aad);
            input.extend_from_slice(data);
            let mut tag = [0u8; TAG_LEN];
            tag.copy_from_slice(&crate::sha256(&input)[..TAG_LEN]);
            tag
        }

        fn apply(&self, nonce: &[u8; 12], data: &mut [u8]) {
            for (i, block) in data.chunks_mut(32).enumerate() {
                let ks = self.keystream(nonce, i as u64);
                for (b, k) in block.iter_mut().zip(ks) {
                    *b ^= k;
                }
            }
        }
    }

    impl Cipher for MixCipher {
        fn derive(password: &[u8], salt: &[u8; SALT_LEN], iterations: u32) -> Result<Self, CryptoError> {
            let mut input = password.to_vec();
            input.extend_from_slice(salt);
            input.extend_from_slice(&iterations.to_le_bytes());
            Ok(MixCipher(crate::sha256(&input)))
        }

        fn seal(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> Result<[u8; TAG_LEN], CryptoError> {
            self.apply(nonce, data);
            Ok(self.mac(nonce, aad, data))
        }

        fn open(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; TAG_LEN]) -> Result<(), CryptoError> {
            if &self.mac(nonce, aad, data) != tag {
                return Err(CryptoError::WrongPassword);
            }
            self.apply(nonce, data);
            Ok(())
        }
    }

    fn seal_with(data: &[u8], chunk: u32, password: &str) -> Vec<u8> {
        let mut sealer = Sealer::<_, MixCipher>::new(Cursor::new(Vec::new()), password, 3, chunk).unwrap();
        for piece in data.chunks(13) {
            sealer.write(piece).unwrap();
        }
        sealer.finish().unwrap().into_inner()
    }

    fn open_with(sealed: &[u8], password: &str) -> Result<Vec<u8>, CryptoError> {
        let mut opener = Opener::<_, MixCipher>::new(sealed, password)?;
        let mut out = Vec::new();
        let mut buf = [0u8; 9];
        loop {
            let n = opener.read(&mut buf)?;
            if n == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buf[..n]);
        }
    }

    #[test]
    fn header_round_trips() {
        let h = Header { iterations: 600_000, chunk: 1 << 20, salt: [3; SALT_LEN], nonce_prefix: [9; NONCE_PREFIX_LEN] };
        let bytes = h.encode();
        assert_eq!(&bytes[..4], b"OWSB");
        assert_eq!(Header::decode(&bytes).unwrap(), h);
    }

    #[test]
    fn header_rejects_unknown_versions_and_ranges() {
        let h = Header { iterations: 10, chunk: 64, salt: [0; SALT_LEN], nonce_prefix: [0; NONCE_PREFIX_LEN] };
        let mut bytes = h.encode();
        bytes[4] = 2;
        assert!(matches!(Header::decode(&bytes), Err(CryptoError::Unsupported(_))));
        let mut bytes = h.encode();
        bytes[12..16].copy_from_slice(&0u32.to_le_bytes());
        assert!(matches!(Header::decode(&bytes), Err(CryptoError::Corrupt(_))));
        let mut bytes = h.encode();
        bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(Header::decode(&bytes), Err(CryptoError::Corrupt(_))));
        let mut bytes = h.encode();
        bytes[8..12].copy_from_slice(&DEFAULT_ITERATIONS.to_le_bytes());
        assert!(Header::decode(&bytes).is_ok());
    }

    struct Reading<R: Read>(Opener<R, MixCipher>);

    impl<R: Read> Read for Reading<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    #[test]
    fn wrong_password_survives_the_decompressor() {
        let packed = crate::compress::compress(b"layered payload").unwrap();
        let sealed = seal_with(&packed, 64, "right");
        let opener = Opener::<_, MixCipher>::new(&sealed[..], "wrong").unwrap();
        let err = crate::compress::Decoder::new(Reading(opener)).err().unwrap();
        assert!(matches!(CryptoError::from(err), CryptoError::WrongPassword));
    }

    #[test]
    fn chunk_boundaries_round_trip() {
        for len in [0usize, 1, 63, 64, 65, 128, 129, 1000] {
            let data: Vec<u8> = (0..len).map(|i| (i * 7) as u8).collect();
            let sealed = seal_with(&data, 64, "pw");
            let chunks = len.div_ceil(64).max(1);
            assert_eq!(sealed.len(), HEADER_LEN + len + chunks * TAG_LEN, "len {len}");
            assert_eq!(open_with(&sealed, "pw").unwrap(), data, "len {len}");
        }
    }

    #[test]
    fn wrong_password_fails_on_first_chunk() {
        let sealed = seal_with(&[1u8; 200], 64, "a");
        assert!(matches!(open_with(&sealed, "b"), Err(CryptoError::WrongPassword)));
    }

    #[test]
    fn truncation_at_chunk_boundary_is_detected() {
        let sealed = seal_with(&[5u8; 200], 64, "pw");
        let cut = HEADER_LEN + 2 * (64 + TAG_LEN);
        assert!(open_with(&sealed[..cut], "pw").is_err());
        assert!(open_with(&sealed[..sealed.len() - 1], "pw").is_err());
    }

    #[test]
    fn reordered_chunks_are_detected() {
        let mut sealed = seal_with(&(0..=255u8).collect::<Vec<_>>(), 64, "pw");
        let a = HEADER_LEN;
        let b = HEADER_LEN + 64 + TAG_LEN;
        let first: Vec<u8> = sealed[a..b].to_vec();
        let second: Vec<u8> = sealed[b..b + 64 + TAG_LEN].to_vec();
        sealed[a..b].copy_from_slice(&second);
        sealed[b..b + 64 + TAG_LEN].copy_from_slice(&first);
        assert!(open_with(&sealed, "pw").is_err());
    }

    #[test]
    fn header_is_authenticated() {
        let mut sealed = seal_with(b"hello", 64, "pw");
        sealed[16] ^= 1;
        assert!(open_with(&sealed, "pw").is_err());
    }
}
