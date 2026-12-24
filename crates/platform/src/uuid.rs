use std::fmt::Write;

pub fn uuid_string(bytes: [u8; 16]) -> String {
    let mut out = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        let _ = write!(out, "{byte:02X}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::uuid_string;

    #[test]
    fn formats_canonical_groups() {
        let bytes = [0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef];
        assert_eq!(uuid_string(bytes), "12345678-9ABC-DEF0-0123-456789ABCDEF");
        assert_eq!(uuid_string([0; 16]), "00000000-0000-0000-0000-000000000000");
    }
}
