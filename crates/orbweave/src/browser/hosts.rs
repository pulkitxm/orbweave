use std::collections::HashMap;

use orbweave_platform::{App, HostId};

pub const HOST_SIZE: (f64, f64) = (1280.0, 800.0);

#[derive(Default)]
pub struct Hosts {
    by_space: HashMap<String, HostId>,
}

impl Hosts {
    pub fn for_space(&mut self, app: &mut App, space_id: &str) -> HostId {
        *self.by_space.entry(space_id.to_owned()).or_insert_with(|| app.create_host(HOST_SIZE.0, HOST_SIZE.1))
    }

    pub fn get(&self, space_id: &str) -> Option<HostId> {
        self.by_space.get(space_id).copied()
    }
}
