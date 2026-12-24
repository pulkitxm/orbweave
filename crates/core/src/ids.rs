pub use orbweave_sys::now_ms;

const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";

pub fn new_id(prefix: &str) -> String {
    let mut raw = [0u8; 8];
    orbweave_sys::random_bytes(&mut raw);
    let mut id = String::with_capacity(prefix.len() + 9);
    id.push_str(prefix);
    id.push('_');
    for b in raw {
        id.push(ALPHABET[b as usize % ALPHABET.len()] as char);
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_have_prefix_and_length() {
        let id = new_id("tab");
        assert!(id.starts_with("tab_"));
        assert_eq!(id.len(), 12);
        assert_ne!(new_id("tab"), new_id("tab"));
    }
}
