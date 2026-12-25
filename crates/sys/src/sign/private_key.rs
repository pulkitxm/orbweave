use super::{PUBLIC_KEY_LEN, SIGNATURE_LEN, SignError};

#[cfg(target_vendor = "apple")]
use super::private_apple as backend;
#[cfg(target_os = "windows")]
use super::private_cng as backend;
#[cfg(all(unix, not(target_vendor = "apple")))]
use super::private_gcrypt as backend;

pub const PRIVATE_KEY_LEN: usize = PUBLIC_KEY_LEN + 32;

pub struct PrivateKey([u8; PRIVATE_KEY_LEN]);

impl PrivateKey {
    pub fn generate() -> Result<PrivateKey, SignError> {
        backend::generate().map(PrivateKey)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<PrivateKey, SignError> {
        let bytes: [u8; PRIVATE_KEY_LEN] = bytes.try_into().map_err(|_| SignError::MalformedKey)?;
        if bytes[0] == 0x04 { Ok(PrivateKey(bytes)) } else { Err(SignError::MalformedKey) }
    }

    pub fn as_bytes(&self) -> &[u8; PRIVATE_KEY_LEN] {
        &self.0
    }

    pub fn public_key(&self) -> [u8; PUBLIC_KEY_LEN] {
        let mut public = [0u8; PUBLIC_KEY_LEN];
        public.copy_from_slice(&self.0[..PUBLIC_KEY_LEN]);
        public
    }

    pub fn sign(&self, message: &[u8]) -> Result<[u8; SIGNATURE_LEN], SignError> {
        backend::sign(&self.0, &crate::sha256(message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sign::verify_p256;

    #[test]
    fn new_keys_sign_messages_that_verify() {
        for round in 0..64u8 {
            let key = PrivateKey::generate().unwrap();
            let message = [round; 40];
            let signature = key.sign(&message).unwrap();
            assert_eq!(verify_p256(&key.public_key(), &message, &signature), Ok(true), "round {round}");
            assert_eq!(verify_p256(&key.public_key(), b"another message", &signature), Ok(false));
        }
    }

    #[cfg(all(unix, not(target_vendor = "apple")))]
    #[test]
    fn a_second_library_accepts_the_signatures() {
        for round in 0..64u8 {
            let key = PrivateKey::generate().unwrap();
            let signature = key.sign(&[round]).unwrap();
            match crate::sign::openssl::verify(&key.public_key(), &crate::sha256(&[round]), &signature) {
                Err(SignError::Unavailable(reason)) => return eprintln!("skipping the libcrypto check: {reason}"),
                verdict => assert_eq!(verdict, Ok(true), "round {round}"),
            }
        }
    }

    #[test]
    fn keys_survive_storage_and_differ() {
        let key = PrivateKey::generate().unwrap();
        let stored = PrivateKey::from_bytes(key.as_bytes()).unwrap();
        assert_eq!(stored.public_key(), key.public_key());
        let signature = stored.sign(b"stored").unwrap();
        assert_eq!(verify_p256(&key.public_key(), b"stored", &signature), Ok(true));
        assert_ne!(PrivateKey::generate().unwrap().as_bytes(), key.as_bytes());
    }

    #[test]
    fn malformed_keys_are_refused() {
        assert!(matches!(PrivateKey::from_bytes(&[4; 96]), Err(SignError::MalformedKey)));
        assert!(matches!(PrivateKey::from_bytes(&[2; PRIVATE_KEY_LEN]), Err(SignError::MalformedKey)));
    }
}
