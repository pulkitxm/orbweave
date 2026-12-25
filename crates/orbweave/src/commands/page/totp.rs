use orbweave_sys::hmac::{Algorithm, hmac};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Totp {
    pub secret: Vec<u8>,
    pub digits: u32,
    pub period: u64,
    pub algorithm: Algorithm,
}

pub fn base32_decode(input: &str) -> Option<Vec<u8>> {
    let mut bits: u64 = 0;
    let mut count = 0u32;
    let mut out = Vec::new();
    for c in input.chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '=') {
        let value = match c.to_ascii_uppercase() {
            letter @ 'A'..='Z' => letter as u64 - 'A' as u64,
            digit @ '2'..='7' => digit as u64 - '2' as u64 + 26,
            _ => return None,
        };
        bits = (bits << 5) | value;
        count += 5;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn query_value<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| pair.split_once('=').filter(|(name, _)| name.eq_ignore_ascii_case(key)).map(|(_, value)| value))
}

impl Totp {
    pub fn parse(stored: &str) -> Option<Totp> {
        let stored = stored.trim();
        if let Some(rest) = stored.strip_prefix("otpauth://") {
            let query = rest.split_once('?')?.1;
            let secret = base32_decode(query_value(query, "secret")?)?;
            let digits = query_value(query, "digits").and_then(|d| d.parse().ok()).filter(|d| (6..=8).contains(d)).unwrap_or(6);
            let period = query_value(query, "period").and_then(|p| p.parse().ok()).filter(|p| *p > 0).unwrap_or(30);
            let algorithm = match query_value(query, "algorithm").map(str::to_ascii_uppercase).as_deref() {
                Some("SHA256") => Algorithm::Sha256,
                _ => Algorithm::Sha1,
            };
            return Some(Totp { secret, digits, period, algorithm });
        }
        Some(Totp { secret: base32_decode(stored)?, digits: 6, period: 30, algorithm: Algorithm::Sha1 })
    }

    pub fn code_at(&self, unix_secs: u64) -> String {
        let counter = unix_secs / self.period;
        let digest = hmac(self.algorithm, &self.secret, &counter.to_be_bytes());
        let offset = (digest[digest.len() - 1] & 0x0f) as usize;
        let binary = (u32::from(digest[offset]) & 0x7f) << 24
            | u32::from(digest[offset + 1]) << 16
            | u32::from(digest[offset + 2]) << 8
            | u32::from(digest[offset + 3]);
        let code = binary % 10u32.pow(self.digits);
        format!("{code:0width$}", width = self.digits as usize)
    }

    pub fn now(&self) -> String {
        let now = u64::try_from(orbweave_sys::now_secs()).unwrap_or(0);
        let left = self.period - now % self.period;
        if left < 3 { self.code_at(now + left) } else { self.code_at(now) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_round_trips_rfc_vectors() {
        assert_eq!(base32_decode("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").unwrap(), b"12345678901234567890");
        assert_eq!(base32_decode("mzxw 6ytb oi======").unwrap(), b"foobar");
        assert!(base32_decode("not base32!").is_none());
    }

    #[test]
    fn codes_match_rfc_6238() {
        let sha1 = Totp { secret: b"12345678901234567890".to_vec(), digits: 8, period: 30, algorithm: Algorithm::Sha1 };
        assert_eq!(sha1.code_at(59), "94287082");
        assert_eq!(sha1.code_at(1_111_111_109), "07081804");
        assert_eq!(sha1.code_at(20_000_000_000), "65353130");
        let sha256 = Totp { secret: b"12345678901234567890123456789012".to_vec(), digits: 8, period: 30, algorithm: Algorithm::Sha256 };
        assert_eq!(sha256.code_at(59), "46119246");
        assert_eq!(sha256.code_at(1_234_567_890), "91819424");
    }

    #[test]
    fn otpauth_uris_parse() {
        let totp = Totp::parse("otpauth://totp/Acme:ada?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&digits=6&issuer=Acme").unwrap();
        assert_eq!(totp.digits, 6);
        assert_eq!(totp.period, 30);
        assert_eq!(totp.code_at(59), "287082");
        assert_eq!(Totp::parse("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").unwrap().code_at(59), "287082");
    }
}
