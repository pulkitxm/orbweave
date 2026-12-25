use std::fmt;

#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(target_os = "windows")]
mod cng;
pub mod der;
#[cfg(all(unix, not(target_vendor = "apple")))]
mod gcrypt;
#[cfg(all(unix, not(target_vendor = "apple")))]
mod openssl;
#[cfg(target_vendor = "apple")]
mod private_apple;
#[cfg(target_os = "windows")]
mod private_cng;
#[cfg(all(unix, not(target_vendor = "apple")))]
mod private_gcrypt;
mod private_key;

pub use private_key::{PRIVATE_KEY_LEN, PrivateKey};

pub const PUBLIC_KEY_LEN: usize = 65;
pub const SIGNATURE_LEN: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignError {
    MalformedKey,
    Unavailable(String),
    Os(String),
}

impl fmt::Display for SignError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignError::MalformedKey => f.write_str("the key is not an uncompressed P-256 point"),
            SignError::Unavailable(m) => write!(f, "no signature backend: {m}"),
            SignError::Os(m) => write!(f, "the OS signature call failed: {m}"),
        }
    }
}

impl std::error::Error for SignError {}

pub fn verify_p256(public_key: &[u8; PUBLIC_KEY_LEN], message: &[u8], signature: &[u8; SIGNATURE_LEN]) -> Result<bool, SignError> {
    if public_key[0] != 0x04 {
        return Err(SignError::MalformedKey);
    }
    let digest = crate::sha256(message);
    backend(public_key, &digest, signature)
}

#[cfg(target_vendor = "apple")]
fn backend(public_key: &[u8; PUBLIC_KEY_LEN], digest: &[u8; 32], signature: &[u8; SIGNATURE_LEN]) -> Result<bool, SignError> {
    apple::verify(public_key, digest, signature)
}

#[cfg(target_os = "windows")]
fn backend(public_key: &[u8; PUBLIC_KEY_LEN], digest: &[u8; 32], signature: &[u8; SIGNATURE_LEN]) -> Result<bool, SignError> {
    cng::verify(public_key, digest, signature)
}

#[cfg(all(unix, not(target_vendor = "apple")))]
fn backend(public_key: &[u8; PUBLIC_KEY_LEN], digest: &[u8; 32], signature: &[u8; SIGNATURE_LEN]) -> Result<bool, SignError> {
    match gcrypt::verify(public_key, digest, signature) {
        Err(SignError::Unavailable(gcrypt)) => match openssl::verify(public_key, digest, signature) {
            Err(SignError::Unavailable(openssl)) => Err(SignError::Unavailable(format!("{gcrypt}; {openssl}"))),
            other => other,
        },
        other => other,
    }
}

pub fn decode_hex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| text.get(i..i + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KAT_PUBLIC: &str = "043ab0eed7f1895dffd6d66a6d71cbbe89c2d97a4d2d0142ac52836aac308f006f3fb73fcaa012386419da1262d420b8071323a01ba15a133fd84e7e8609ad6bdf";
    const KAT_MESSAGE: &str = "6f726277656176652d7570646174652d76310a7b22736368656d61223a317d";
    const KAT_SIGNATURE: &str =
        "94fac24a0bb79b97fd7271a59e3750bb4575322560457a34a8f5e85a5336948d152e48b81ec47d07846bf3696637334fa683bfe9cb8ecfab29a88e0564c3b46c";
    const OPENSSL_VECTORS: &str = include_str!("../../tests/fixtures/p256/vectors.txt");

    fn key(hex: &str) -> [u8; PUBLIC_KEY_LEN] {
        decode_hex(hex).unwrap().try_into().unwrap()
    }

    fn sig(hex: &str) -> [u8; SIGNATURE_LEN] {
        decode_hex(hex).unwrap().try_into().unwrap()
    }

    fn assert_every_flip_fails(public: &[u8; PUBLIC_KEY_LEN], message: &[u8], signature: &[u8; SIGNATURE_LEN]) {
        for bit in 0..message.len() * 8 {
            let mut tampered = message.to_vec();
            tampered[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(verify_p256(public, &tampered, signature), Ok(false), "message bit {bit}");
        }
        for bit in 0..SIGNATURE_LEN * 8 {
            let mut tampered = *signature;
            tampered[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(verify_p256(public, message, &tampered), Ok(false), "signature bit {bit}");
        }
    }

    #[test]
    fn known_answer_vector_verifies() {
        let message = decode_hex(KAT_MESSAGE).unwrap();
        assert_eq!(&message, b"orbweave-update-v1\n{\"schema\":1}");
        assert_eq!(verify_p256(&key(KAT_PUBLIC), &message, &sig(KAT_SIGNATURE)), Ok(true));
    }

    #[test]
    fn every_single_bit_flip_of_the_known_answer_fails() {
        assert_every_flip_fails(&key(KAT_PUBLIC), &decode_hex(KAT_MESSAGE).unwrap(), &sig(KAT_SIGNATURE));
    }

    #[test]
    fn openssl_vectors_verify_and_reject() {
        let mut seen = 0;
        for line in OPENSSL_VECTORS.lines().filter(|l| !l.trim().is_empty()) {
            let parts: Vec<&str> = line.split_whitespace().collect();
            let [expect, public, message, signature] = parts[..] else { panic!("bad vector line {line}") };
            let message = decode_hex(message).unwrap();
            let got = verify_p256(&key(public), &message, &sig(signature));
            assert_eq!(got, Ok(expect == "valid"), "vector {line}");
            seen += 1;
        }
        assert!(seen >= 6, "only {seen} vectors");
    }

    #[test]
    fn openssl_vector_bit_flips_fail() {
        let line = OPENSSL_VECTORS.lines().find(|l| l.starts_with("valid")).unwrap();
        let parts: Vec<&str> = line.split_whitespace().collect();
        assert_every_flip_fails(&key(parts[1]), &decode_hex(parts[2]).unwrap(), &sig(parts[3]));
    }

    #[test]
    fn malformed_keys_are_errors() {
        let message = decode_hex(KAT_MESSAGE).unwrap();
        let signature = sig(KAT_SIGNATURE);
        let mut compressed = key(KAT_PUBLIC);
        compressed[0] = 0x02;
        assert_eq!(verify_p256(&compressed, &message, &signature), Err(SignError::MalformedKey));
        let mut off_curve = key(KAT_PUBLIC);
        off_curve[64] ^= 1;
        assert_ne!(verify_p256(&off_curve, &message, &signature), Ok(true));
        let zero = [0u8; PUBLIC_KEY_LEN];
        assert_eq!(verify_p256(&zero, &message, &signature), Err(SignError::MalformedKey));
    }

    #[test]
    fn zero_signature_is_rejected() {
        let message = decode_hex(KAT_MESSAGE).unwrap();
        assert_ne!(verify_p256(&key(KAT_PUBLIC), &message, &[0u8; SIGNATURE_LEN]), Ok(true));
    }

    #[test]
    fn hex_decoding() {
        assert_eq!(decode_hex("00ff10"), Some(vec![0, 255, 16]));
        assert_eq!(decode_hex("0"), None);
        assert_eq!(decode_hex("zz"), None);
    }
}
