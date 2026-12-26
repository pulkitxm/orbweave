use std::collections::BTreeSet;

use serde_json::Value;

use crate::formats::origin_of;
use crate::slices::data::{SiteData, site_matches};

const DATABASE_SUFFIX: &str = ".indexeddb.leveldb";

fn is_web_scheme(scheme: &str) -> bool {
    scheme == "http" || scheme == "https"
}

pub fn page_origin(url: &str) -> Option<String> {
    let origin = origin_of(url);
    let (scheme, host) = origin.split_once("://")?;
    (is_web_scheme(scheme) && !host.is_empty()).then(|| origin.clone())
}

pub fn origin_with_port(url: &str) -> Option<String> {
    page_origin(url).filter(|origin| origin.rsplit(':').next().is_some_and(|port| port.parse::<u16>().is_ok()))
}

pub fn database_origin(folder: &str) -> Option<String> {
    let (rest, port) = folder.strip_suffix(DATABASE_SUFFIX)?.rsplit_once('_')?;
    let (scheme, host) = rest.split_once('_')?;
    let port: u16 = port.parse().ok()?;
    if !is_web_scheme(scheme) || host.is_empty() {
        return None;
    }
    let host = if host.starts_with('[') { host.replace('_', ":") } else { host.to_string() };
    Some(if port == 0 { format!("{scheme}://{host}") } else { format!("{scheme}://{host}:{port}") })
}

pub fn origin_host(origin: &str) -> String {
    let authority = origin.split_once("://").map_or(origin, |(_, authority)| authority);
    match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default().to_string(),
        None => authority.split(':').next().unwrap_or_default().to_string(),
    }
}

pub fn cookie_host(domain: &str) -> String {
    domain.trim_start_matches('.').trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase()
}

pub fn chosen(host: &str, sites: &[String]) -> bool {
    sites.is_empty() || sites.iter().any(|site| site_matches(host, site))
}

pub fn origins_to_clear(sites: &[String], known: &[String], cookie_hosts: &[String]) -> Vec<String> {
    let mut origins: BTreeSet<String> = known.iter().filter(|origin| chosen(&origin_host(origin), sites)).cloned().collect();
    let named = cookie_hosts.iter().filter(|host| !sites.is_empty() && chosen(host, sites));
    for host in sites.iter().chain(named) {
        let host = if host.contains(':') { format!("[{host}]") } else { host.clone() };
        origins.insert(format!("https://{host}"));
        origins.insert(format!("http://{host}"));
    }
    origins.into_iter().collect()
}

fn type_names(kind: SiteData) -> &'static [&'static str] {
    match kind {
        SiteData::Cookies => &[],
        SiteData::Storage => &["file_systems", "indexeddb", "local_storage", "websql", "service_workers", "storage_buckets"],
        SiteData::Cache => &["cache_storage", "shader_cache"],
    }
}

pub fn storage_types(kinds: &[SiteData]) -> String {
    kinds.iter().flat_map(|kind| type_names(*kind)).copied().collect::<Vec<_>>().join(",")
}

pub fn holds_data(response: &str, kinds: &[SiteData]) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(response) else {
        return false;
    };
    value["usageBreakdown"].as_array().is_some_and(|parts| {
        parts.iter().any(|part| {
            part["usage"].as_f64().is_some_and(|usage| usage > 0.0)
                && part["storageType"].as_str().is_some_and(|name| kinds.iter().any(|kind| type_names(*kind).contains(&name)))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    #[test]
    fn database_folders_name_their_origin() {
        assert_eq!(database_origin("https_app.example.com_0.indexeddb.leveldb").as_deref(), Some("https://app.example.com"));
        assert_eq!(database_origin("http_127.0.0.1_8080.indexeddb.leveldb").as_deref(), Some("http://127.0.0.1:8080"));
        assert_eq!(database_origin("https_a_b.example.com_0.indexeddb.leveldb").as_deref(), Some("https://a_b.example.com"));
        assert_eq!(database_origin("http_[__1]_8080.indexeddb.leveldb").as_deref(), Some("http://[::1]:8080"));
        assert_eq!(database_origin("https_app.example.com_0.indexeddb.blob"), None);
        assert_eq!(database_origin("orbweave_app_0.indexeddb.leveldb"), None);
        assert_eq!(database_origin("https_example.com_x.indexeddb.leveldb"), None);
        assert_eq!(database_origin("notes.txt"), None);
    }

    #[test]
    fn only_web_pages_have_an_origin() {
        assert_eq!(page_origin("https://Example.com/a?b").as_deref(), Some("https://example.com"));
        assert_eq!(page_origin("http://127.0.0.1:8080/").as_deref(), Some("http://127.0.0.1:8080"));
        for url in ["about:blank", "data:text/html,hi", "file:///C:/a.html", "orbweave://app/index.html", ""] {
            assert_eq!(page_origin(url), None, "{url}");
        }
    }

    #[test]
    fn only_origins_that_name_a_port_are_remembered() {
        assert_eq!(origin_with_port("http://127.0.0.1:8080/a").as_deref(), Some("http://127.0.0.1:8080"));
        assert_eq!(origin_with_port("http://[::1]:3000/").as_deref(), Some("http://[::1]:3000"));
        for url in ["https://example.com/a:80", "http://[::1]/", "about:blank", "file:///C:/a.html"] {
            assert_eq!(origin_with_port(url), None, "{url}");
        }
    }

    #[test]
    fn hosts_drop_ports_dots_and_brackets() {
        assert_eq!(origin_host("https://example.com:8443"), "example.com");
        assert_eq!(origin_host("http://[::1]:80"), "::1");
        assert_eq!(cookie_host(".Example.com"), "example.com");
        assert_eq!(cookie_host("[::1]"), "::1");
    }

    #[test]
    fn a_site_covers_its_known_ports_and_subdomains_only() {
        let origins = origins_to_clear(
            &texts(&["example.com"]),
            &texts(&["https://example.com:8443", "https://other.test"]),
            &texts(&["app.example.com", "notexample.com"]),
        );
        assert_eq!(
            origins,
            ["http://app.example.com", "http://example.com", "https://app.example.com", "https://example.com", "https://example.com:8443",]
        );
        assert_eq!(origins_to_clear(&texts(&["::1"]), &[], &[]), ["http://[::1]", "https://[::1]"]);
    }

    #[test]
    fn no_site_means_every_known_origin() {
        assert_eq!(origins_to_clear(&[], &texts(&["https://a.test"]), &texts(&["b.test"])), ["https://a.test"]);
        assert!(chosen("a.test", &[]));
    }

    #[test]
    fn storage_types_follow_the_kinds() {
        assert_eq!(storage_types(&[SiteData::Cookies]), "");
        assert_eq!(storage_types(&[SiteData::Cache]), "cache_storage,shader_cache");
        let storage = storage_types(&[SiteData::Cookies, SiteData::Storage]);
        assert!(storage.contains("local_storage") && !storage.contains("cache_storage") && !storage.contains("cookies"));
    }

    #[test]
    fn usage_counts_only_for_the_chosen_kinds() {
        let response = r#"{"usage":12,"quota":100,"usageBreakdown":[{"storageType":"indexeddb","usage":12},{"storageType":"cache_storage","usage":0}]}"#;
        assert!(holds_data(response, &[SiteData::Storage]));
        assert!(!holds_data(response, &[SiteData::Cache]));
        assert!(!holds_data(response, &[SiteData::Cookies]));
        assert!(!holds_data("nope", &SiteData::ALL));
    }
}
