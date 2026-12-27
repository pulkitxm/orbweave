const STYLE: &str = include_str!("failure.css");
const SCRIPT: &str = include_str!("failure.js");
const LONGEST: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Offline,
    NameNotFound,
    Refused,
    TimedOut,
    BlockedPort,
    NotSecure,
    Dropped,
    NoFile,
    Other,
}

impl Failure {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn from_glib(domain: &str, code: i32, online: bool) -> Self {
        const NAME_NOT_FOUND: i32 = 0;
        const FILE_DOES_NOT_EXIST: i32 = 303;
        match (domain, code) {
            ("g-resolver-error-quark", NAME_NOT_FOUND) if online => Self::NameNotFound,
            ("g-resolver-error-quark", _) | ("g-io-error-quark", 38) => Self::Offline,
            ("g-io-error-quark", 37) if !online => Self::Offline,
            ("g-io-error-quark", 24) => Self::TimedOut,
            ("g-io-error-quark", 39) => Self::Refused,
            ("g-io-error-quark", 34 | 44) => Self::Dropped,
            ("g-io-error-quark", 1 | 14) | ("WebKitNetworkError", FILE_DOES_NOT_EXIST) => Self::NoFile,
            ("g-tls-error-quark", _) => Self::NotSecure,
            _ => Self::Other,
        }
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn from_foundation(domain: &str, code: isize) -> Self {
        const RESTRICTED_PORT: isize = 103;
        match (domain, code) {
            ("WebKitErrorDomain", RESTRICTED_PORT) => Self::BlockedPort,
            ("NSURLErrorDomain", -1009 | -1018 | -1019 | -1020) => Self::Offline,
            ("NSURLErrorDomain", -1003 | -1006) => Self::NameNotFound,
            ("NSURLErrorDomain", -1004) => Self::Refused,
            ("NSURLErrorDomain", -1001) => Self::TimedOut,
            ("NSURLErrorDomain", -1206..=-1200) => Self::NotSecure,
            ("NSURLErrorDomain", -1005) => Self::Dropped,
            ("NSURLErrorDomain", -1102..=-1100) => Self::NoFile,
            _ => Self::Other,
        }
    }

    pub(crate) fn of_refused_address(url: &str) -> Self {
        let host = authority(url).rsplit_once(']').map_or(authority(url), |(_, port)| port);
        if host.contains(':') { Self::BlockedPort } else { Self::Other }
    }

    fn said(self) -> (&'static str, &'static str) {
        match self {
            Self::Offline => ("This computer cannot reach the internet.", "Check the Wi-Fi or the network cable, then try again."),
            Self::NameNotFound => ("There is no site with this name.", "Check the address for a typing mistake."),
            Self::Refused => ("The site refused the connection.", "It may be down for a while. Try again in a few minutes."),
            Self::TimedOut => ("The site took too long to answer.", "It may be busy, or the connection is slow. Try again in a moment."),
            Self::BlockedPort => (
                "The port in this address is blocked, because it belongs to another kind of service than a site.",
                "Check the number after the colon in the address.",
            ),
            Self::NotSecure => (
                "A secure connection to this site could not be made.",
                "The site may be set up wrongly, or this network gets in the way. Try again later or on another network.",
            ),
            Self::Dropped => ("The site ended the connection before the page arrived.", "Try again in a moment."),
            Self::NoFile => ("This file could not be opened.", "It may have been moved, renamed or deleted. Check the address."),
            Self::Other => ("The site could not be reached.", "Try again in a moment. If other sites open, this one may be down."),
        }
    }
}

pub(crate) fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn authority(url: &str) -> &str {
    let authority = url.split_once("://").map_or("", |(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(rest));
    authority.rsplit_once('@').map_or(authority, |(_, host)| host)
}

fn shown(url: &str) -> String {
    let site = authority(url);
    let whole = match url.split_once("://") {
        Some((scheme, rest)) if !site.is_empty() => {
            let path = &rest[rest.find(['/', '?', '#']).unwrap_or(rest.len())..];
            format!("{scheme}://{site}{path}")
        }
        _ => url.to_owned(),
    };
    match whole.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}\u{2026}", &whole[..end]),
        None => whole,
    }
}

pub(crate) fn failure_html(url: &str, failure: Failure, detail: &str) -> String {
    let address = escape_markup(&shown(url));
    let site = escape_markup(authority(url));
    let title = if site.is_empty() { &address } else { &site };
    let target = escape_markup(url).replace('"', "&quot;");
    let detail = escape_markup(detail);
    let (happened, advice) = failure.said();
    format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'\">\
         <title>{title}</title><style>{STYLE}</style>\
         <main><svg viewBox=\"0 0 16 16\" aria-hidden=\"true\"><path d=\"M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2zM2 8h12M8 2c2 1.8 2.6 3.8 2.6 6S10 12.2 8 14M8 2C6 3.8 5.4 5.8 5.4 8S6 12.2 8 14\"/></svg>\
         <h1>This page did not open</h1><p class=\"address\" dir=\"ltr\">{address}</p>\
         <p id=\"happened\">{happened}</p><p id=\"advice\">{advice}</p>\
         <button type=\"button\" id=\"retry\" aria-describedby=\"happened advice\" data-address=\"{target}\">Try again</button>\
         <p class=\"detail\">{detail}</p></main><script>{SCRIPT}</script></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::Failure::{BlockedPort, Dropped, NameNotFound, NoFile, NotSecure, Offline, Other, Refused, TimedOut};
    use super::*;

    const ALL: [Failure; 9] = [Offline, NameNotFound, Refused, TimedOut, BlockedPort, NotSecure, Dropped, NoFile, Other];

    #[test]
    fn text_carries_no_markup() {
        assert_eq!(escape_markup("a & <b>bold</b>"), "a &amp; &lt;b&gt;bold&lt;/b&gt;");
        assert_eq!(escape_markup("plain"), "plain");
    }

    #[test]
    fn a_failure_page_names_the_site_the_address_and_the_reason() {
        let page = failure_html("https://shop.test/a?b=<img>\" onclick=\"x", Refused, "It is <closed>");
        assert!(page.contains("<title>shop.test</title>") && page.contains("It is &lt;closed&gt;"), "{page}");
        assert!(page.contains("https://shop.test/a?b=&lt;img&gt;") && !page.contains("<img>"), "{page}");
        assert!(page.contains("&lt;img&gt;&quot; onclick=&quot;x\">Try again") && !page.contains("<closed>"), "{page}");
    }

    #[test]
    fn the_reason_comes_before_the_words_of_the_engine() {
        for failure in ALL {
            let page = failure_html("https://shop.test/", failure, "engine words 39");
            let (happened, advice) = failure.said();
            let place = |text: &str| page.find(text).unwrap_or_else(|| panic!("{failure:?} does not say {text}"));
            assert!(place(happened) < place(advice) && place(advice) < place("Try again</button>"), "{failure:?}");
            assert!(place("Try again</button>") < place("engine words 39"), "{failure:?}");
        }
    }

    #[test]
    fn every_failure_has_its_own_sentence() {
        let said: std::collections::HashSet<_> = ALL.iter().map(|failure| failure.said().0).collect();
        assert_eq!(said.len(), ALL.len());
    }

    #[test]
    fn a_name_before_the_host_cannot_pose_as_the_site() {
        let page = failure_html("https://bank.test:word@evil.test/x", Refused, "");
        assert!(page.contains("<title>evil.test</title>") && page.contains(">https://evil.test/x</p>"), "{page}");
        assert!(failure_html("file:///missing", NoFile, "").contains("<title>file:///missing</title>"));
    }

    #[test]
    fn an_endless_address_is_cut_but_tried_again_whole() {
        let url = format!("https://shop.test/{}", "\u{e9}".repeat(5000));
        assert_eq!(shown(&url).chars().count(), LONGEST + 1);
        assert!(failure_html(&url, Other, "").contains(&format!("data-address=\"{url}\"")));
    }

    #[test]
    fn glib_errors_are_told_apart() {
        let glib = |domain, code| Failure::from_glib(domain, code, true);
        assert_eq!(glib("g-resolver-error-quark", 0), NameNotFound);
        assert_eq!(glib("g-resolver-error-quark", 1), Offline);
        assert_eq!(Failure::from_glib("g-resolver-error-quark", 0, false), Offline);
        assert_eq!(glib("g-io-error-quark", 38), Offline);
        assert_eq!(glib("g-io-error-quark", 37), Other);
        assert_eq!(Failure::from_glib("g-io-error-quark", 37, false), Offline);
        assert_eq!(glib("g-io-error-quark", 39), Refused);
        assert_eq!(Failure::from_glib("g-io-error-quark", 39, false), Refused);
        assert_eq!(glib("g-io-error-quark", 24), TimedOut);
        assert_eq!(glib("g-io-error-quark", 44), Dropped);
        assert_eq!(glib("g-tls-error-quark", 2), NotSecure);
        assert_eq!(glib("WebKitNetworkError", 303), NoFile);
        assert_eq!(glib("WebKitNetworkError", 300), Other);
    }

    #[test]
    fn foundation_errors_are_told_apart() {
        let codes = [
            (-1009, Offline),
            (-1003, NameNotFound),
            (-1006, NameNotFound),
            (-1004, Refused),
            (-1001, TimedOut),
            (-1200, NotSecure),
            (-1206, NotSecure),
            (-1005, Dropped),
            (-1100, NoFile),
            (-1000, Other),
        ];
        for (code, failure) in codes {
            assert_eq!(Failure::from_foundation("NSURLErrorDomain", code), failure, "{code}");
        }
        assert_eq!(Failure::from_foundation("WebKitErrorDomain", 103), BlockedPort);
        assert_eq!(Failure::from_foundation("WebKitErrorDomain", -1009), Other);
    }

    #[test]
    fn a_refused_address_with_a_port_is_a_blocked_port() {
        assert_eq!(Failure::of_refused_address("http://127.0.0.1:1/"), BlockedPort);
        assert_eq!(Failure::of_refused_address("http://[::1]:22/"), BlockedPort);
        assert_eq!(Failure::of_refused_address("http://[::1]/a:1"), Other);
        assert_eq!(Failure::of_refused_address("http://a:b@shop.test/"), Other);
    }
}
