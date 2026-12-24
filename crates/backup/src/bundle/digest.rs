pub const DIGEST_CHUNK: usize = 1 << 20;
pub const DIGEST_PREFIX: &str = "sha256x1m:";

pub struct Digest {
    pending: Vec<u8>,
    chunk_hashes: Vec<u8>,
}

impl Default for Digest {
    fn default() -> Self {
        Self::new()
    }
}

impl Digest {
    pub fn new() -> Self {
        Digest { pending: Vec::new(), chunk_hashes: Vec::new() }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            let room = DIGEST_CHUNK - self.pending.len();
            let take = room.min(data.len());
            self.pending.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.pending.len() == DIGEST_CHUNK {
                self.chunk_hashes.extend_from_slice(&orbweave_sys::sha256(&self.pending));
                self.pending.clear();
            }
        }
    }

    pub fn finish(mut self) -> String {
        if !self.pending.is_empty() || self.chunk_hashes.is_empty() {
            self.chunk_hashes.extend_from_slice(&orbweave_sys::sha256(&self.pending));
        }
        format!("{DIGEST_PREFIX}{}", orbweave_sys::hash::hex(&orbweave_sys::sha256(&self.chunk_hashes)))
    }
}

pub fn chunked_sha256(data: &[u8]) -> String {
    let mut digest = Digest::new();
    digest.update(data);
    digest.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_matches_one_shot_across_chunk_edges() {
        let data: Vec<u8> = (0..(DIGEST_CHUNK * 2 + 5)).map(|i| (i % 253) as u8).collect();
        let whole = chunked_sha256(&data);
        let mut parts = Digest::new();
        for piece in data.chunks(77_777) {
            parts.update(piece);
        }
        assert_eq!(parts.finish(), whole);
        assert!(whole.starts_with(DIGEST_PREFIX));
        assert_ne!(chunked_sha256(&data[..DIGEST_CHUNK]), chunked_sha256(&data[..DIGEST_CHUNK + 1]));
    }

    #[test]
    fn empty_input_has_a_stable_digest() {
        let empty_sha = orbweave_sys::sha256(b"");
        let expected = format!("{DIGEST_PREFIX}{}", orbweave_sys::hash::hex(&orbweave_sys::sha256(&empty_sha)));
        assert_eq!(chunked_sha256(b""), expected);
    }
}
