use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::link_cleaning::after_web_scheme;
use crate::types::{Store, WebViewId};

pub(crate) const MAX_HOST: usize = 253;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DangerousSites {
    hosts: Vec<u64>,
    addresses: Vec<u64>,
}

#[derive(Default)]
struct Guard {
    sites: Option<DangerousSites>,
    allowed: HashSet<(Store, String)>,
    stores: HashMap<WebViewId, Store>,
}

thread_local! {
    static GUARD: RefCell<Guard> = RefCell::new(Guard::default());
}

enum Entry {
    Host(u64),
    Address(u64),
}

fn key(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn sorted(mut keys: Vec<u64>) -> Vec<u64> {
    keys.sort_unstable();
    keys.dedup();
    keys.shrink_to_fit();
    keys
}

fn split_address(address: &str) -> Option<(String, String)> {
    let address = address.split('#').next()?;
    let (authority, rest) = address.split_at(address.find(['/', '?']).unwrap_or(address.len()));
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let end = if host.starts_with('[') { host.find(']').map(|at| at + 1) } else { host.find(':') };
    let host = host[..end.unwrap_or(host.len())].trim_end_matches('.').to_ascii_lowercase();
    let path = if rest.starts_with('/') { rest.to_owned() } else { format!("/{rest}") };
    (!host.is_empty()).then_some((host, path))
}

fn private_v4(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    let shared = first == 100 && (64..128).contains(&second);
    address.is_loopback() || address.is_private() || address.is_link_local() || first == 0 || shared
}

fn private_v6(address: Ipv6Addr) -> bool {
    let embedded = address.to_ipv4_mapped().is_some_and(private_v4);
    embedded || address.is_loopback() || address.is_unspecified() || address.is_unique_local() || address.is_unicast_link_local()
}

fn ip_address(host: &str) -> Option<IpAddr> {
    host.trim_start_matches('[').trim_end_matches(']').parse().ok()
}

fn never_blocked(host: &str) -> bool {
    match ip_address(host) {
        Some(IpAddr::V4(address)) => private_v4(address),
        Some(IpAddr::V6(address)) => private_v6(address),
        None => !host.contains('.') || host.ends_with(".localhost"),
    }
}

fn read_line(line: &str) -> Option<Entry> {
    let line = line.trim();
    if line.starts_with(['!', '#', '@']) {
        return None;
    }
    let rule = line.strip_prefix("||").and_then(|rule| rule.split('^').next());
    let entry = rule.or_else(|| line.split_whitespace().take_while(|word| !word.starts_with('#')).last())?;
    let address = after_web_scheme(entry);
    let (host, path) = split_address(address.unwrap_or(entry))?;
    if never_blocked(&host) || !host.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.:[]".contains(&byte)) {
        return None;
    }
    let whole_host = address.is_none() && !entry.contains(['/', '?']);
    Some(if whole_host { Entry::Host(key(&host)) } else { Entry::Address(key(&format!("{host}{path}"))) })
}

impl DangerousSites {
    pub fn read(list: &str) -> Self {
        let (mut hosts, mut addresses) = (Vec::new(), Vec::new());
        for entry in list.lines().filter_map(read_line) {
            match entry {
                Entry::Host(key) => hosts.push(key),
                Entry::Address(key) => addresses.push(key),
            }
        }
        DangerousSites { hosts: sorted(hosts), addresses: sorted(addresses) }
    }

    pub fn joined(lists: &[DangerousSites]) -> Self {
        let all = |keys: fn(&DangerousSites) -> &[u64]| sorted(lists.iter().flat_map(keys).copied().collect());
        DangerousSites { hosts: all(|list| &list.hosts), addresses: all(|list| &list.addresses) }
    }

    pub fn len(&self) -> usize {
        self.hosts.len() + self.addresses.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lists_host(&self, host: &str) -> bool {
        let listed = |host: &str| self.hosts.binary_search(&key(host)).is_ok();
        if ip_address(host).is_some() {
            return listed(host);
        }
        let parents = host.match_indices('.').map(|(at, _)| &host[at + 1..]);
        let parents = parents.filter(|parent| parent.len() <= MAX_HOST && parent.contains('.'));
        std::iter::once(host).chain(parents).any(listed)
    }

    fn lists_address(&self, host: &str, path: &str) -> bool {
        let page = path.split('?').next().unwrap_or(path);
        [path, page].iter().any(|path| self.addresses.binary_search(&key(&format!("{host}{path}"))).is_ok())
    }

    fn dangerous_host(&self, url: &str) -> Option<String> {
        let (host, path) = split_address(after_web_scheme(url)?)?;
        (!never_blocked(&host) && (self.lists_host(&host) || self.lists_address(&host, &path))).then_some(host)
    }
}

impl Guard {
    fn blocks(&self, webview: WebViewId, url: &str) -> bool {
        let Some(host) = self.sites.as_ref().and_then(|sites| sites.dangerous_host(url)) else {
            return false;
        };
        self.stores.get(&webview).is_none_or(|store| !self.allowed.contains(&(*store, host)))
    }

    fn allow(&mut self, store: Store, url: &str) {
        if let Some((host, _)) = after_web_scheme(url).and_then(split_address) {
            self.allowed.insert((store, host));
        }
    }
}

pub fn set_dangerous_sites(sites: Option<DangerousSites>) {
    GUARD.with_borrow_mut(|guard| guard.sites = sites);
}

pub fn allow_dangerous_site(store: Store, url: &str) {
    GUARD.with_borrow_mut(|guard| guard.allow(store, url));
}

pub(crate) fn opened(webview: WebViewId, store: Store) {
    GUARD.with_borrow_mut(|guard| guard.stores.insert(webview, store));
}

pub(crate) fn closed(webview: WebViewId) {
    GUARD.with_borrow_mut(|guard| guard.stores.remove(&webview));
}

pub fn opens_dangerous_site(webview: WebViewId, url: &str) -> bool {
    GUARD.with_borrow(|guard| guard.blocks(webview, url))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOSTS: &str = "# Title: made up\n0.0.0.0 bad.test\n0.0.0.0 shop.example.com # note\n\n127.0.0.1 localhost\n0.0.0.0 0.0.0.0\n";
    const RULES: &str = "! Title: made up\n[Adblock Plus]\n||rule.test^\n||files.test/a/tool.zip^$all\n||files.test/view?id=7&part=2^$all\n@@||fine.test^\n||203.0.113.9^\n";
    const PLAIN: &str =
        "Plain.Test\n198.51.100.7\n[2001:db8::7]\nhttps://pages.test/login?id=1\nhttp://pages.test:8080/open\nhttps://root.test\n";

    fn sites() -> DangerousSites {
        DangerousSites::joined(&[HOSTS, RULES, PLAIN].map(DangerousSites::read))
    }

    fn blocks(url: &str) -> bool {
        sites().dangerous_host(url).is_some()
    }

    #[test]
    fn listed_hosts_and_everything_below_them_are_dangerous() {
        for url in [
            "http://bad.test/",
            "https://BAD.test:8443/any?x#y",
            "https://bad.test.",
            "https://user:pass@bad.test/",
            "https://a.b.bad.test/",
            "https://shop.example.com",
            "https://rule.test/",
            "https://plain.test/",
            "http://203.0.113.9/x",
            "http://198.51.100.7:81/",
            "http://[2001:db8::7]/",
        ] {
            assert!(blocks(url), "{url}");
        }
        for url in [
            "https://notbad.test/",
            "https://bad.test.example/",
            "https://example.com/",
            "https://test/",
            "https://bad.test@fine.test/",
            "https://fine.test/?next=https://bad.test/",
            "http://1.203.0.113.9.test/",
            "about:blank",
            "file:///bad.test",
            "",
        ] {
            assert!(!blocks(url), "{url}");
        }
    }

    #[test]
    fn a_listed_address_leaves_the_rest_of_its_host_alone() {
        for url in [
            "https://files.test/a/tool.zip",
            "http://files.test/a/tool.zip?mirror=2#top",
            "https://files.test/view?id=7&part=2",
            "https://pages.test/login?id=1",
            "http://pages.test/open",
            "https://root.test/",
            "https://root.test/?from=mail",
        ] {
            assert!(blocks(url), "{url}");
        }
        for url in [
            "https://files.test/",
            "https://files.test/a/tool.zip.txt",
            "https://files.test/view?id=8",
            "https://pages.test/login",
            "https://pages.test/login?id=2",
            "https://pages.test/Open",
            "https://root.test/about",
            "https://sub.pages.test/open",
        ] {
            assert!(!blocks(url), "{url}");
        }
    }

    #[test]
    fn this_computer_and_private_networks_are_never_dangerous() {
        let listed = "localhost\nintranet\napp.localhost\n127.0.0.1\n127.8.8.8\n10.0.0.1\n172.16.0.1\n192.168.1.1\n169.254.1.1\n100.64.0.1\n0.0.0.0\n[::1]\n[fd00::1]\n[fe80::1]\n[::ffff:10.0.0.1]\n";
        let sites = DangerousSites::read(listed);
        assert!(sites.is_empty(), "{sites:?}");
        for host in listed.lines() {
            let everything = DangerousSites { hosts: vec![key(host)], addresses: vec![key(&format!("{host}/"))] };
            assert_eq!(everything.dangerous_host(&format!("http://{host}/")), None, "{host}");
        }
        assert!(!DangerousSites::read("100.128.0.1\n172.32.0.1").is_empty());
    }

    #[test]
    fn entries_are_kept_once_in_order() {
        let sites =
            DangerousSites::joined(&["b.test\na.test\n", "a.test\nhttps://a.test/x\nnot a host!\n<html>\n"].map(DangerousSites::read));
        assert_eq!((sites.hosts.len(), sites.addresses.len(), sites.len()), (2, 1, 3));
        assert!(sites.hosts.is_sorted());
    }

    #[test]
    fn an_allowed_host_is_allowed_in_one_space_only() {
        let (home, work) = (Store::Persistent([1; 16]), Store::Persistent([2; 16]));
        let mut guard = Guard { sites: Some(sites()), ..Guard::default() };
        guard.stores.extend([(WebViewId(1), home), (WebViewId(2), work)]);
        guard.allow(home, "http://bad.test/first");
        assert!(!guard.blocks(WebViewId(1), "https://bad.test/second"));
        assert!(guard.blocks(WebViewId(1), "https://sub.bad.test/"));
        assert!(guard.blocks(WebViewId(1), "https://rule.test/"));
        assert!(guard.blocks(WebViewId(2), "https://bad.test/first"));
        assert!(guard.blocks(WebViewId(3), "https://bad.test/first"));
        guard.sites = None;
        assert!(!guard.blocks(WebViewId(2), "https://bad.test/"));
    }
}
