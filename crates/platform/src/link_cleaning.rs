use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::types::WebViewId;

static CLEANING: AtomicBool = AtomicBool::new(false);

pub const TRACKING_PARAMETERS: &[&str] = &[
    "fbclid",
    "gclid",
    "gclsrc",
    "dclid",
    "gbraid",
    "wbraid",
    "msclkid",
    "yclid",
    "twclid",
    "ttclid",
    "igshid",
    "li_fat_id",
    "mc_eid",
    "mc_cid",
    "_hsenc",
    "_hsmi",
    "__hssc",
    "__hstc",
    "__hsfp",
    "hsctatracking",
    "mkt_tok",
    "oly_anon_id",
    "oly_enc_id",
    "_openstat",
    "vero_id",
    "vero_conv",
    "rb_clickid",
    "s_cid",
    "ss_email_id",
    "ml_subscriber",
    "ml_subscriber_hash",
    "ck_subscriber_id",
    "epik",
    "srsltid",
    "_kx",
    "wickedid",
];

pub const TRACKING_PREFIXES: &[&str] = &["utm_", "__s_", "pk_"];

pub const TRACKING_REDIRECTORS: &[(&str, &str, &str)] = &[
    ("google.com", "/url", "q"),
    ("google.com", "/url", "url"),
    ("l.facebook.com", "/l.php", "u"),
    ("lm.facebook.com", "/l.php", "u"),
    ("l.instagram.com", "/", "u"),
    ("l.threads.com", "/", "u"),
    ("youtube.com", "/redirect", "q"),
    ("out.reddit.com", "", "url"),
    ("linkedin.com", "/redir/redirect", "url"),
    ("t.umblr.com", "/redirect", "z"),
    ("duckduckgo.com", "/l/", "uddg"),
    ("steamcommunity.com", "/linkfilter/", "u"),
    ("steamcommunity.com", "/linkfilter/", "url"),
    ("vk.com", "/away.php", "to"),
    ("away.vk.com", "/away.php", "to"),
    ("slack-redir.net", "/link", "url"),
    ("exit.sc", "/", "url"),
];

const MAX_REDIRECTORS: usize = 4;

pub fn set_link_cleaning(enabled: bool) {
    CLEANING.store(enabled, Ordering::SeqCst);
}

pub fn link_cleaning() -> bool {
    CLEANING.load(Ordering::SeqCst)
}

fn tracking(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    TRACKING_PARAMETERS.contains(&name.as_str()) || TRACKING_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

pub(crate) fn after_web_scheme(url: &str) -> Option<&str> {
    ["https://", "http://"].iter().find_map(|scheme| {
        let start = url.get(..scheme.len())?;
        start.eq_ignore_ascii_case(scheme).then(|| &url[scheme.len()..])
    })
}

fn decode_parameter(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = match bytes[index] {
            b'+' => b' ',
            b'%' => {
                let digits = value.get(index + 1..index + 3).filter(|digits| digits.bytes().all(|digit| digit.is_ascii_hexdigit()))?;
                index += 2;
                u8::from_str_radix(digits, 16).ok()?
            }
            byte => byte,
        };
        index += 1;
        if byte.is_ascii_graphic() {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    Some(out)
}

fn redirect_destination(url: &str, redirectors: &[(&str, &str, &str)]) -> Option<String> {
    let address = after_web_scheme(url)?.split('#').next()?;
    let (page, query) = address.split_once('?')?;
    let (host, path) = page.split_at(page.find('/').unwrap_or(page.len()));
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let path = if path.is_empty() { "/" } else { path };
    redirectors
        .iter()
        .filter(|(known, at, _)| *known == host && (at.is_empty() || *at == path))
        .filter_map(|(_, _, name)| query.split('&').find_map(|pair| pair.split_once('=').filter(|(key, _)| key == name)))
        .filter_map(|(_, value)| decode_parameter(value))
        .find(|destination| after_web_scheme(destination).is_some_and(|rest| !rest.is_empty() && !rest.starts_with(['/', '?', '#'])))
}

fn direct_url(url: &str, redirectors: &[(&str, &str, &str)]) -> Option<String> {
    let mut found: Option<String> = None;
    for _ in 0..MAX_REDIRECTORS {
        match redirect_destination(found.as_deref().unwrap_or(url), redirectors) {
            Some(next) => found = Some(next),
            None => break,
        }
    }
    found
}

pub fn clean_url(url: &str) -> Option<String> {
    let direct = direct_url(url, TRACKING_REDIRECTORS);
    without_tracking(direct.as_deref().unwrap_or(url)).or(direct)
}

fn without_tracking(url: &str) -> Option<String> {
    after_web_scheme(url)?;
    let (rest, fragment) = match url.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (url, None),
    };
    let (base, query) = rest.split_once('?')?;
    let pairs: Vec<&str> = query.split('&').collect();
    let kept: Vec<&str> =
        pairs.iter().copied().filter(|pair| !pair.is_empty() && !tracking(pair.split('=').next().unwrap_or_default())).collect();
    if kept.len() == pairs.iter().filter(|pair| !pair.is_empty()).count() {
        return None;
    }
    let mut clean = base.to_owned();
    if !kept.is_empty() {
        clean.push('?');
        clean.push_str(&kept.join("&"));
    }
    if let Some(fragment) = fragment {
        clean.push('#');
        clean.push_str(fragment);
    }
    Some(clean)
}

thread_local! {
    static CLEANED_MOVES: RefCell<CleanedMoves> = RefCell::new(CleanedMoves::default());
}

#[derive(Default)]
pub(crate) struct CleanedMoves {
    views: HashMap<WebViewId, HashSet<String>>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn cleaned_moves<R>(act: impl FnOnce(&mut CleanedMoves) -> R) -> R {
    CLEANED_MOVES.with_borrow_mut(act)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl CleanedMoves {
    pub(crate) fn clean(&self, id: WebViewId, url: &str, page: &str) -> Option<String> {
        let document = |address: &str| address.split('#').next().unwrap_or_default().to_owned();
        let clean = clean_url(url)?;
        let repeats = self.views.get(&id).is_some_and(|cleaned| cleaned.contains(&clean));
        (!repeats && document(&clean) != document(page)).then_some(clean)
    }

    pub(crate) fn took(&mut self, id: WebViewId, clean: &str) {
        self.views.entry(id).or_default().insert(clean.to_owned());
    }

    pub(crate) fn forget(&mut self, id: WebViewId) {
        self.views.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracking_parameters_are_removed_and_the_rest_is_kept() {
        assert_eq!(
            clean_url("https://shop.test/item?id=7&utm_source=mail&UTM_Medium=x&fbclid=abc#reviews").as_deref(),
            Some("https://shop.test/item?id=7#reviews")
        );
        assert_eq!(clean_url("https://a.test/?gclid=1").as_deref(), Some("https://a.test/"));
        assert_eq!(clean_url("https://a.test/?q=utm_source&page=2"), None);
        assert_eq!(clean_url("https://a.test/path"), None);
        assert_eq!(clean_url("about:blank?utm_source=x"), None);
        assert_eq!(clean_url("https://a.test/#?utm_source=x"), None);
    }

    const HOPS: &[(&str, &str, &str)] = &[("hop.test", "/out", "to"), ("hop.test", "/out", "u"), ("any.test", "", "next")];

    #[test]
    fn known_redirectors_give_up_their_destination() {
        let direct = |url: &str| direct_url(url, HOPS);
        assert_eq!(
            direct("https://hop.test/out?id=1&to=https%3A%2F%2Fshop.test%2Fitem%3Fid%3D7%26a%3Db%23part&sig=x").as_deref(),
            Some("https://shop.test/item?id=7&a=b#part")
        );
        assert_eq!(direct("HTTP://WWW.Hop.Test/out?u=http://a.test/").as_deref(), Some("http://a.test/"));
        assert_eq!(direct("https://any.test/t3_abc?next=https://a.test").as_deref(), Some("https://a.test"));
        assert_eq!(direct("https://any.test?next=https://a.test/a+b%C3%A9").as_deref(), Some("https://a.test/a%20b%C3%A9"));
        let nested = "https://hop.test/out?to=https%3A%2F%2Fany.test%2F%3Fnext%3Dhttps%253A%252F%252Fa.test%252F";
        assert_eq!(direct(nested).as_deref(), Some("https://a.test/"));
    }

    #[test]
    fn other_addresses_and_destinations_are_left_alone() {
        for url in [
            "https://hop.test/out",
            "https://hop.test/other?to=https://a.test/",
            "https://hop.test.evil.test/out?to=https://a.test/",
            "https://hop.test@evil.test/out?to=https://a.test/",
            "https://hop.test/out?go=https://a.test/",
            "https://hop.test/out#?to=https://a.test/",
            "https://hop.test/out?to=javascript:alert(1)",
            "https://hop.test/out?to=file:///etc/hosts",
            "https://hop.test/out?to=data:text/html,x",
            "https://hop.test/out?to=//a.test/",
            "https://hop.test/out?to=/path",
            "https://hop.test/out?to=https://",
            "https://hop.test/out?to=https:///a.test",
            "https://hop.test/out?to=%68ttps%3A%2F%2Fa.test%2",
            "https://hop.test/out?to=",
        ] {
            assert_eq!(direct_url(url, HOPS), None, "{url}");
        }
    }

    #[test]
    fn a_loop_of_redirectors_ends() {
        let mut url = "https://a.test/".to_owned();
        for _ in 0..MAX_REDIRECTORS + 2 {
            url = format!("https://any.test/?next={}", url.replace('%', "%25").replace('&', "%26"));
        }
        assert!(direct_url(&url, HOPS).is_some_and(|direct| direct.starts_with("https://any.test/")));
    }

    #[test]
    fn listed_redirectors_lead_to_a_clean_destination() {
        for (host, path, name) in TRACKING_REDIRECTORS {
            let url = format!("https://{host}{path}?{name}=https%3A%2F%2Fexample.com%2F%3Fid%3D7%26utm_source%3Dx");
            assert_eq!(clean_url(&url).as_deref(), Some("https://example.com/?id=7"), "{url}");
        }
    }

    #[test]
    fn a_page_that_insists_on_a_tracked_address_gets_it() {
        let (id, tracked, clean) = (WebViewId(7), "https://a.test/item?utm_source=x", "https://a.test/item");
        let mut moves = CleanedMoves::default();
        assert_eq!(moves.clean(id, tracked, "https://b.test/").as_deref(), Some(clean));
        assert_eq!(moves.clean(id, tracked, "https://a.test/item#part"), None, "a page never moves to itself");
        moves.took(id, clean);
        assert_eq!(moves.clean(id, tracked, "https://b.test/"), None, "an address is cleaned once");
        assert_eq!(moves.clean(WebViewId(8), tracked, "https://b.test/").as_deref(), Some(clean));
        assert_eq!(moves.clean(id, "https://a.test/other?gclid=1", "https://b.test/").as_deref(), Some("https://a.test/other"));
        moves.forget(id);
        assert_eq!(moves.clean(id, tracked, "https://b.test/").as_deref(), Some(clean), "a person starts afresh");
    }

    #[test]
    fn link_cleaning_round_trips() {
        let before = link_cleaning();
        set_link_cleaning(true);
        assert!(link_cleaning());
        set_link_cleaning(false);
        assert!(!link_cleaning());
        set_link_cleaning(before);
    }
}
