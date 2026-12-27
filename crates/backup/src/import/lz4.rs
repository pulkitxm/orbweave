pub const MOZ_LZ4_MAGIC: &[u8; 8] = b"mozLz40\0";
pub const MAX_OUTPUT: usize = 256 << 20;
const MAX_GROWTH: usize = 255;

fn extended_length(src: &[u8], pos: &mut usize, mut len: usize) -> Result<usize, String> {
    if len != 15 {
        return Ok(len);
    }
    loop {
        let byte = *src.get(*pos).ok_or("lz4 length runs past the input")?;
        *pos += 1;
        len = len.checked_add(byte as usize).ok_or("lz4 length overflows")?;
        if byte != 255 {
            return Ok(len);
        }
    }
}

pub fn decompress_block(src: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    if expected > MAX_OUTPUT.min(src.len().saturating_mul(MAX_GROWTH)) {
        return Err(format!("lz4 output of {expected} bytes is too large"));
    }
    let mut out: Vec<u8> = Vec::with_capacity(expected);
    let mut pos = 0;
    while pos < src.len() {
        let token = src[pos];
        pos += 1;
        let literals = extended_length(src, &mut pos, (token >> 4) as usize)?;
        let end = pos.checked_add(literals).filter(|e| *e <= src.len()).ok_or("lz4 literals run past the input")?;
        if out.len() + literals > expected {
            return Err("lz4 output is larger than declared".into());
        }
        out.extend_from_slice(&src[pos..end]);
        pos = end;
        if pos == src.len() {
            break;
        }
        let offset_bytes = src.get(pos..pos + 2).ok_or("lz4 match offset is truncated")?;
        let offset = u16::from_le_bytes([offset_bytes[0], offset_bytes[1]]) as usize;
        pos += 2;
        if offset == 0 || offset > out.len() {
            return Err(format!("lz4 match offset {offset} is invalid"));
        }
        let length = extended_length(src, &mut pos, (token & 15) as usize)? + 4;
        if out.len() + length > expected {
            return Err("lz4 output is larger than declared".into());
        }
        let start = out.len() - offset;
        for i in 0..length {
            let byte = out[start + i];
            out.push(byte);
        }
    }
    if out.len() != expected {
        return Err(format!("lz4 produced {} bytes, expected {expected}", out.len()));
    }
    Ok(out)
}

pub fn decompress_moz_lz4(data: &[u8]) -> Result<Vec<u8>, String> {
    let rest = data.strip_prefix(&MOZ_LZ4_MAGIC[..]).ok_or("not a mozLz4 file")?;
    let size = rest.get(..4).ok_or("mozLz4 header is truncated")?;
    let size = u32::from_le_bytes([size[0], size[1], size[2], size[3]]) as usize;
    decompress_block(&rest[4..], size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_only_block() {
        let mut block = vec![0x50];
        block.extend_from_slice(b"hello");
        assert_eq!(decompress_block(&block, 5).unwrap(), b"hello");
    }

    #[test]
    fn overlapping_match_repeats_bytes() {
        let block = [0x15, b'a', 0x01, 0x00, 0x00];
        let block_with_tail = [&block[..4], &[0x10, b'!']].concat();
        assert_eq!(decompress_block(&block_with_tail, 1 + 9 + 1).unwrap(), b"aaaaaaaaaa!");
    }

    #[test]
    fn long_literal_and_match_lengths() {
        let mut block = vec![0xF0, 0x05];
        block.extend((0..20u8).map(|i| b'a' + i));
        let mut with_match = block.clone();
        with_match[0] = 0xFF;
        with_match.extend_from_slice(&[20, 0, 255, 10]);
        with_match.push(0x00);
        let out = decompress_block(&with_match, 20 + 15 + 255 + 10 + 4).unwrap();
        assert_eq!(&out[..20], &out[20..40]);
        assert_eq!(out.len(), 304);
        assert_eq!(decompress_block(&block, 20).unwrap().len(), 20);
    }

    #[test]
    fn malformed_blocks_are_rejected() {
        assert!(decompress_block(&[0x50, b'a'], 5).is_err());
        assert!(decompress_block(&[0x11, b'a', 0x05, 0x00], 10).is_err());
        assert!(decompress_block(&[0x11, b'a', 0x00, 0x00], 10).is_err());
        assert!(decompress_block(&[0x50, b'h', b'e', b'l', b'l', b'o'], 3).is_err());
        assert!(decompress_block(&[0x50, b'h', b'e', b'l', b'l', b'o'], 9).is_err());
        assert!(decompress_moz_lz4(b"mozLz40\0\x01").is_err());
        assert!(decompress_moz_lz4(b"nope").is_err());
    }
}
