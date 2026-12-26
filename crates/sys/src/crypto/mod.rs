use std::fmt;
use std::io::{self, Chain, Cursor, Read, Seek, Write};

#[cfg(any(test, not(target_vendor = "apple")))]
mod framed;

#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(target_os = "windows")]
mod cng;
#[cfg(all(unix, not(target_vendor = "apple")))]
mod gcrypt;

pub const AEA_MAGIC: [u8; 4] = *b"AEA1";
pub const FRAMED_MAGIC: [u8; 4] = *b"OWSB";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    AppleEncryptedArchive,
    Aes256GcmPbkdf2,
}

impl Algorithm {
    pub fn id(self) -> &'static str {
        match self {
            Algorithm::AppleEncryptedArchive => "aea-scrypt-aesctr-hmac",
            Algorithm::Aes256GcmPbkdf2 => "aes-256-gcm-pbkdf2-sha256",
        }
    }

    pub fn from_magic(prefix: &[u8]) -> Option<Self> {
        if prefix.starts_with(&AEA_MAGIC) {
            Some(Algorithm::AppleEncryptedArchive)
        } else if prefix.starts_with(&FRAMED_MAGIC) {
            Some(Algorithm::Aes256GcmPbkdf2)
        } else {
            None
        }
    }

    pub fn native() -> Self {
        if cfg!(target_vendor = "apple") { Algorithm::AppleEncryptedArchive } else { Algorithm::Aes256GcmPbkdf2 }
    }

    pub fn is_available(self) -> bool {
        self == Self::native()
    }
}

#[derive(Debug)]
pub enum CryptoError {
    EmptyPassword,
    WrongPassword,
    Corrupt(String),
    Unsupported(String),
    Os(String),
    Io(io::Error),
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CryptoError::EmptyPassword => f.write_str("the password is empty"),
            CryptoError::WrongPassword => f.write_str("wrong password or damaged data"),
            CryptoError::Corrupt(m) => write!(f, "sealed data is damaged: {m}"),
            CryptoError::Unsupported(m) => write!(f, "unsupported: {m}"),
            CryptoError::Os(m) => write!(f, "OS crypto failed: {m}"),
            CryptoError::Io(e) => write!(f, "io: {e}"),
        }
    }
}

impl std::error::Error for CryptoError {}

impl From<io::Error> for CryptoError {
    fn from(e: io::Error) -> Self {
        match e.get_ref().and_then(|inner| inner.downcast_ref::<CryptoError>()) {
            Some(CryptoError::WrongPassword) => CryptoError::WrongPassword,
            Some(CryptoError::Corrupt(m)) => CryptoError::Corrupt(m.clone()),
            _ => CryptoError::Io(e),
        }
    }
}

impl From<CryptoError> for io::Error {
    fn from(e: CryptoError) -> Self {
        match e {
            CryptoError::Io(inner) => inner,
            CryptoError::Unsupported(_) => io::Error::new(io::ErrorKind::Unsupported, e),
            other => io::Error::new(io::ErrorKind::InvalidData, other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RawCipher {
    AesCbcEncrypt,
    AesCbcDecrypt,
    Rc4,
}

fn raw_cipher(cipher: RawCipher, key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<(), CryptoError> {
    if data.is_empty() {
        return Ok(());
    }
    #[cfg(target_vendor = "apple")]
    return apple::raw_cipher(cipher, key, iv, data);
    #[cfg(target_os = "windows")]
    return cng::raw_cipher(cipher, key, iv, data);
    #[cfg(all(unix, not(target_vendor = "apple")))]
    return gcrypt::raw_cipher(cipher, key, iv, data);
}

fn aes_cbc(cipher: RawCipher, key: &[u8], iv: &[u8; 16], data: &mut [u8]) -> Result<(), CryptoError> {
    if !matches!(key.len(), 16 | 32) || !data.len().is_multiple_of(16) {
        return Err(CryptoError::Unsupported("AES needs a key of 16 or 32 bytes and whole blocks".into()));
    }
    raw_cipher(cipher, key, iv, data)
}

pub fn aes_cbc_encrypt(key: &[u8], iv: &[u8; 16], data: &mut [u8]) -> Result<(), CryptoError> {
    aes_cbc(RawCipher::AesCbcEncrypt, key, iv, data)
}

pub fn aes_cbc_decrypt(key: &[u8], iv: &[u8; 16], data: &mut [u8]) -> Result<(), CryptoError> {
    aes_cbc(RawCipher::AesCbcDecrypt, key, iv, data)
}

pub fn rc4(key: &[u8], data: &mut [u8]) -> Result<(), CryptoError> {
    if !(5..=32).contains(&key.len()) {
        return Err(CryptoError::Unsupported("RC4 needs a key of 5 to 32 bytes".into()));
    }
    raw_cipher(RawCipher::Rc4, key, &[], data)
}

#[cfg(target_vendor = "apple")]
type NativeSealer<W> = apple::Sealer<W>;
#[cfg(target_vendor = "apple")]
type NativeOpener<R> = apple::Opener<R>;

#[cfg(target_os = "windows")]
type NativeSealer<W> = framed::Sealer<W, cng::AesGcm>;
#[cfg(target_os = "windows")]
type NativeOpener<R> = framed::Opener<R, cng::AesGcm>;

#[cfg(all(unix, not(target_vendor = "apple")))]
type NativeSealer<W> = framed::Sealer<W, gcrypt::AesGcm>;
#[cfg(all(unix, not(target_vendor = "apple")))]
type NativeOpener<R> = framed::Opener<R, gcrypt::AesGcm>;

pub struct SealWriter<W: Write + Seek + Send> {
    inner: NativeSealer<W>,
}

impl<W: Write + Seek + Send> SealWriter<W> {
    pub fn algorithm(&self) -> Algorithm {
        Algorithm::native()
    }

    pub fn finish(self) -> Result<W, CryptoError> {
        self.inner.finish()
    }
}

impl<W: Write + Seek + Send> Write for SealWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn seal_writer<W: Write + Seek + Send>(inner: W, password: &str) -> Result<SealWriter<W>, CryptoError> {
    if password.is_empty() {
        return Err(CryptoError::EmptyPassword);
    }
    #[cfg(target_vendor = "apple")]
    let sealer = apple::Sealer::new(inner, password)?;
    #[cfg(not(target_vendor = "apple"))]
    let sealer = framed::Sealer::new(inner, password, framed::DEFAULT_ITERATIONS, framed::DEFAULT_CHUNK)?;
    Ok(SealWriter { inner: sealer })
}

pub type PrefixedReader<R> = Chain<Cursor<[u8; 4]>, R>;

pub struct OpenReader<R: Read + Send> {
    inner: NativeOpener<PrefixedReader<R>>,
}

impl<R: Read + Send> Read for OpenReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

pub fn open_reader<R: Read + Send>(mut inner: R, password: &str) -> Result<OpenReader<R>, CryptoError> {
    if password.is_empty() {
        return Err(CryptoError::EmptyPassword);
    }
    let mut magic = [0u8; 4];
    inner.read_exact(&mut magic).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            CryptoError::Corrupt("too short to be sealed data".into())
        } else {
            CryptoError::Io(e)
        }
    })?;
    let algorithm = Algorithm::from_magic(&magic).ok_or_else(|| CryptoError::Corrupt("unknown sealed data format".into()))?;
    if !algorithm.is_available() {
        return Err(CryptoError::Unsupported(format!("{} cannot be opened on this OS", algorithm.id())));
    }
    let prefixed = Cursor::new(magic).chain(inner);
    #[cfg(target_vendor = "apple")]
    let opener = apple::Opener::new(prefixed, password)?;
    #[cfg(not(target_vendor = "apple"))]
    let opener = framed::Opener::new(prefixed, password)?;
    Ok(OpenReader { inner: opener })
}

pub fn seal(plaintext: &[u8], password: &str) -> Result<Vec<u8>, CryptoError> {
    let mut writer = seal_writer(Cursor::new(Vec::new()), password)?;
    writer.write_all(plaintext)?;
    Ok(writer.finish()?.into_inner())
}

pub fn open(sealed: &[u8], password: &str) -> Result<Vec<u8>, CryptoError> {
    let mut reader = open_reader(sealed, password)?;
    let mut out = Vec::new();
    reader.read_to_end(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(hex: &str) -> Vec<u8> {
        hex.as_bytes().chunks(2).map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap()).collect()
    }

    #[test]
    fn aes_cbc_matches_sp_800_38a() {
        let iv: [u8; 16] = std::array::from_fn(|index| index as u8);
        let plain = bytes("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
        for (key, sealed) in [
            ("2b7e151628aed2a6abf7158809cf4f3c", "7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b2"),
            (
                "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4",
                "f58c4c04d6e5f1ba779eabfb5f7bfbd69cfc4e967edb808d679f777bc6702c7d",
            ),
        ] {
            let mut data = plain.clone();
            aes_cbc_encrypt(&bytes(key), &iv, &mut data).unwrap();
            assert_eq!(data, bytes(sealed));
            aes_cbc_decrypt(&bytes(key), &iv, &mut data).unwrap();
            assert_eq!(data, plain);
        }
    }

    #[test]
    fn rc4_matches_rfc_6229() {
        for (key, stream) in
            [("0102030405", "b2396305f03dc027ccc3524a0a1118a8"), ("0102030405060708090a0b0c0d0e0f10", "9ac7cc9a609d1ef7b2932899cde41b97")]
        {
            let mut data = vec![0u8; 16];
            rc4(&bytes(key), &mut data).unwrap();
            assert_eq!(data, bytes(stream));
        }
    }

    #[test]
    fn raw_ciphers_refuse_wrong_sizes() {
        assert!(aes_cbc_decrypt(&[0; 24], &[0; 16], &mut [0; 16]).is_err());
        assert!(aes_cbc_decrypt(&[0; 16], &[0; 16], &mut [0; 15]).is_err());
        assert!(aes_cbc_encrypt(&[0; 16], &[0; 16], &mut []).is_ok());
        assert!(rc4(&[0; 4], &mut [0; 1]).is_err());
    }

    #[test]
    fn magic_detection() {
        assert_eq!(Algorithm::from_magic(b"AEA1rest"), Some(Algorithm::AppleEncryptedArchive));
        assert_eq!(Algorithm::from_magic(b"OWSB\x01"), Some(Algorithm::Aes256GcmPbkdf2));
        assert_eq!(Algorithm::from_magic(b"zzzz"), None);
        assert!(Algorithm::native().is_available());
    }

    #[test]
    fn buffer_round_trip() {
        let data = b"session cookies and settings".repeat(100);
        let sealed = seal(&data, "correct horse").unwrap();
        assert_eq!(Algorithm::from_magic(&sealed), Some(Algorithm::native()));
        assert!(!sealed.windows(data.len().min(28)).any(|w| w == &data[..28]));
        assert_eq!(open(&sealed, "correct horse").unwrap(), data);
    }

    #[test]
    fn wrong_password_is_rejected() {
        let sealed = seal(b"secret", "right").unwrap();
        assert!(matches!(open(&sealed, "wrong"), Err(CryptoError::WrongPassword)));
    }

    #[test]
    fn empty_input_round_trips() {
        let sealed = seal(b"", "pw").unwrap();
        assert_eq!(open(&sealed, "pw").unwrap(), b"");
    }

    #[test]
    fn empty_password_is_refused() {
        assert!(matches!(seal(b"x", ""), Err(CryptoError::EmptyPassword)));
    }

    #[test]
    fn tampering_is_detected() {
        let data = vec![7u8; 5000];
        let mut sealed = seal(&data, "pw").unwrap();
        let at = sealed.len() - 10;
        sealed[at] ^= 0x55;
        assert!(open(&sealed, "pw").is_err());
    }

    #[test]
    fn garbage_is_corrupt() {
        assert!(matches!(open(b"nope, not sealed", "pw"), Err(CryptoError::Corrupt(_))));
        assert!(matches!(open(b"ab", "pw"), Err(CryptoError::Corrupt(_))));
    }

    #[test]
    fn stream_after_prefix_keeps_prefix() {
        let mut file = Cursor::new(Vec::new());
        file.write_all(b"HEAD").unwrap();
        let mut writer = seal_writer(file, "pw").unwrap();
        let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        for chunk in big.chunks(7777) {
            writer.write_all(chunk).unwrap();
        }
        let bytes = writer.finish().unwrap().into_inner();
        assert_eq!(&bytes[..4], b"HEAD");
        let mut reader = open_reader(&bytes[4..], "pw").unwrap();
        let mut out = Vec::new();
        reader.read_to_end(&mut out).unwrap();
        assert_eq!(out, big);
    }

    fn assert_send<T: Send>() {}

    #[test]
    fn streams_are_send_on_every_os() {
        assert_send::<SealWriter<Cursor<Vec<u8>>>>();
        assert_send::<OpenReader<&[u8]>>();
    }

    #[cfg(not(target_vendor = "apple"))]
    mod known_answers {
        use super::super::CryptoError;
        #[cfg(target_os = "windows")]
        use super::super::cng::{AesGcm, pbkdf2_sha256};
        use super::super::framed::Cipher;
        #[cfg(all(unix, not(target_vendor = "apple")))]
        use super::super::gcrypt::{AesGcm, pbkdf2_sha256};

        const KEY: &str = "feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308";
        const NONCE: &str = "cafebabefacedbaddecaf888";
        const AAD: &str = "feedfacedeadbeeffeedfacedeadbeefabaddad2";
        const PLAIN: &str =
            "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39";
        const SEALED: &str =
            "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662";
        const TAG: &str = "76fc6ece0f4e1768cddf8853bb2d551b";
        const PBKDF2_KEY: &str = "c914cc4f06cc6e8f46d157e3a1b5aa7abceebb17bb0444cd4c4ac16ca2ae9864";

        fn unhex(text: &str) -> Vec<u8> {
            (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
        }

        #[test]
        fn aes_256_gcm_matches_nist_test_case_16() {
            let key: [u8; 32] = unhex(KEY).try_into().unwrap();
            let nonce: [u8; 12] = unhex(NONCE).try_into().unwrap();
            let aad = unhex(AAD);
            let cipher = AesGcm::with_key(&key).unwrap();
            let mut data = unhex(PLAIN);
            let tag = cipher.seal(&nonce, &aad, &mut data).unwrap();
            assert_eq!(data, unhex(SEALED));
            assert_eq!(tag.to_vec(), unhex(TAG));
            cipher.open(&nonce, &aad, &mut data, &tag).unwrap();
            assert_eq!(data, unhex(PLAIN));
            let mut forged = tag;
            forged[0] ^= 1;
            let mut again = unhex(SEALED);
            assert!(matches!(cipher.open(&nonce, &aad, &mut again, &forged), Err(CryptoError::WrongPassword)));
        }

        #[test]
        fn pbkdf2_sha256_matches_the_reference() {
            let salt: [u8; 16] = std::array::from_fn(|i| i as u8);
            assert_eq!(pbkdf2_sha256(b"correct horse", &salt, 1000).unwrap().to_vec(), unhex(PBKDF2_KEY));
        }
    }

    #[test]
    fn foreign_algorithm_is_unsupported() {
        let foreign: &[u8] =
            if Algorithm::native() == Algorithm::AppleEncryptedArchive { b"OWSB\x01\x01\x01\x00" } else { b"AEA1\x05\x00\x00\x00" };
        assert!(matches!(open(foreign, "pw"), Err(CryptoError::Unsupported(_))));
    }
}
