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
    inner.read_exact(&mut magic).map_err(|_| CryptoError::Corrupt("too short to be sealed data".into()))?;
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

    #[test]
    fn foreign_algorithm_is_unsupported() {
        let foreign: &[u8] =
            if Algorithm::native() == Algorithm::AppleEncryptedArchive { b"OWSB\x01\x01\x01\x00" } else { b"AEA1\x05\x00\x00\x00" };
        assert!(matches!(open(foreign, "pw"), Err(CryptoError::Unsupported(_))));
    }
}
