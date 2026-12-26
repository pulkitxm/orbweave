#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertificateFault {
    Expired,
    WrongName,
    NotTrusted,
    ClockWrong,
}

impl CertificateFault {
    pub fn name(self) -> &'static str {
        match self {
            Self::Expired => "expired",
            Self::WrongName => "name",
            Self::NotTrusted => "trust",
            Self::ClockWrong => "clock",
        }
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn from_glib(flags: u32) -> Vec<CertificateFault> {
    const BAD_IDENTITY: u32 = 1 << 1;
    const NOT_ACTIVATED: u32 = 1 << 2;
    const EXPIRED: u32 = 1 << 3;
    let known = [
        (NOT_ACTIVATED, CertificateFault::ClockWrong),
        (EXPIRED, CertificateFault::Expired),
        (BAD_IDENTITY, CertificateFault::WrongName),
        (!(NOT_ACTIVATED | EXPIRED | BAD_IDENTITY), CertificateFault::NotTrusted),
    ];
    let found: Vec<_> = known.iter().filter(|(flag, _)| flags & flag != 0).map(|(_, fault)| *fault).collect();
    if found.is_empty() { vec![CertificateFault::NotTrusted] } else { found }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn from_foundation(code: isize, trust: Option<isize>) -> Option<CertificateFault> {
    const BAD_DATE: isize = -1201;
    const UNTRUSTED: isize = -1202;
    const UNKNOWN_ROOT: isize = -1203;
    const NOT_YET_VALID: isize = -1204;
    const HOST_MISMATCH: isize = -67602;
    const EXPIRED: isize = -67818;
    const NOT_VALID_YET: isize = -67819;
    let general = match code {
        BAD_DATE => CertificateFault::Expired,
        UNTRUSTED | UNKNOWN_ROOT => CertificateFault::NotTrusted,
        NOT_YET_VALID => CertificateFault::ClockWrong,
        _ => return None,
    };
    Some(match trust {
        Some(HOST_MISMATCH) => CertificateFault::WrongName,
        Some(EXPIRED) => CertificateFault::Expired,
        Some(NOT_VALID_YET) => CertificateFault::ClockWrong,
        _ => general,
    })
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn from_webview2(status: i32, valid_from: Option<f64>, now: f64) -> Option<CertificateFault> {
    const NAME_IS_INCORRECT: i32 = 1;
    const EXPIRED: i32 = 2;
    const REVOKED: i32 = 4;
    const INVALID: i32 = 5;
    match status {
        EXPIRED if valid_from.is_some_and(|from| from > now) => Some(CertificateFault::ClockWrong),
        EXPIRED => Some(CertificateFault::Expired),
        NAME_IS_INCORRECT => Some(CertificateFault::WrongName),
        REVOKED | INVALID => Some(CertificateFault::NotTrusted),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::CertificateFault::{ClockWrong, Expired, NotTrusted, WrongName};
    use super::*;

    #[test]
    fn every_fault_glib_reports_is_named() {
        assert_eq!(from_glib(1), [NotTrusted]);
        assert_eq!(from_glib(2), [WrongName]);
        assert_eq!(from_glib(4), [ClockWrong]);
        assert_eq!(from_glib(8), [Expired]);
        assert_eq!(from_glib(1 | 2 | 8), [Expired, WrongName, NotTrusted]);
        for flags in [0, 16, 32, 64] {
            assert_eq!(from_glib(flags), [NotTrusted], "{flags}");
        }
    }

    #[test]
    fn foundation_calls_a_wrong_name_untrusted_until_the_trust_is_asked() {
        assert_eq!(from_foundation(-1202, None), Some(NotTrusted));
        assert_eq!(from_foundation(-1202, Some(-67602)), Some(WrongName));
        assert_eq!(from_foundation(-1202, Some(-67818)), Some(Expired));
        assert_eq!(from_foundation(-1202, Some(-67843)), Some(NotTrusted));
        assert_eq!(from_foundation(-1201, None), Some(Expired));
        assert_eq!(from_foundation(-1201, Some(-67819)), Some(ClockWrong));
        assert_eq!(from_foundation(-1203, None), Some(NotTrusted));
        assert_eq!(from_foundation(-1204, None), Some(ClockWrong));
        assert_eq!(from_foundation(-1200, None), None);
        assert_eq!(from_foundation(-1004, Some(-67602)), None);
    }

    #[test]
    fn webview2_calls_a_certificate_of_tomorrow_expired() {
        assert_eq!(from_webview2(2, Some(200.0), 100.0), Some(ClockWrong));
        assert_eq!(from_webview2(2, Some(50.0), 100.0), Some(Expired));
        assert_eq!(from_webview2(2, None, 100.0), Some(Expired));
        assert_eq!(from_webview2(1, None, 100.0), Some(WrongName));
        assert_eq!(from_webview2(4, None, 100.0), Some(NotTrusted));
        assert_eq!(from_webview2(5, None, 100.0), Some(NotTrusted));
        for other in [0, 3, 6, 9, 14] {
            assert_eq!(from_webview2(other, None, 100.0), None, "{other}");
        }
    }
}
