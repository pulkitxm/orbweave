use super::UNSUPPORTED;
use crate::slices::data::SiteData;
use crate::types::{Reply, Store};

impl super::App {
    pub fn site_data_sites(&mut self, _store: Store, reply: Reply<Vec<String>>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn clear_site_data(&mut self, _store: Store, _sites: Vec<String>, _kinds: Vec<SiteData>, reply: Reply<Vec<String>>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn clear_recent_site_data(&mut self, _store: Store, _kinds: Vec<SiteData>, _since_ms: i64, reply: Reply<()>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }
}
