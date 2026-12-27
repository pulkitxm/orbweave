#[derive(Debug)]
pub enum DataEvent {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SiteData {
    Cookies,
    Storage,
    Cache,
}

impl SiteData {
    pub const ALL: [SiteData; 3] = [SiteData::Cookies, SiteData::Storage, SiteData::Cache];
    pub const NAMES: &'static [&'static str] = &["cookies", "storage", "cache"];

    pub fn as_str(self) -> &'static str {
        match self {
            SiteData::Cookies => "cookies",
            SiteData::Storage => "storage",
            SiteData::Cache => "cache",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        SiteData::ALL.into_iter().find(|kind| kind.as_str() == text)
    }

    pub const fn limited_in_time(self) -> bool {
        match self {
            SiteData::Cookies => cfg!(not(target_os = "linux")),
            SiteData::Storage => cfg!(windows),
            SiteData::Cache => true,
        }
    }
}

#[cfg(not(target_os = "linux"))]
impl crate::App {
    pub fn lasting_sites(&mut self, store: crate::Store, reply: crate::Reply<Vec<String>>) {
        self.site_data_sites(store, reply);
    }
}

pub fn site_matches(record: &str, site: &str) -> bool {
    let record = record.trim().trim_end_matches('.').to_ascii_lowercase();
    let site = site.trim().trim_end_matches('.').to_ascii_lowercase();
    !record.is_empty() && (record == site || site.ends_with(&format!(".{record}")) || record.ends_with(&format!(".{site}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_have_stable_names() {
        for kind in SiteData::ALL {
            assert_eq!(SiteData::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(SiteData::parse("history"), None);
        assert_eq!(SiteData::NAMES.len(), SiteData::ALL.len());
    }

    #[test]
    fn records_match_their_site_and_its_subdomains() {
        assert!(site_matches("example.com", "example.com"));
        assert!(site_matches("example.com", "app.example.com"));
        assert!(site_matches("app.example.com", "example.com"));
        assert!(site_matches("Example.COM.", "example.com"));
        assert!(!site_matches("example.com", "notexample.com"));
        assert!(!site_matches("", "example.com"));
    }
}
