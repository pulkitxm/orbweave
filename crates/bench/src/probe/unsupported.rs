use super::{Proc, Usage};

pub fn processes() -> Vec<Proc> {
    Vec::new()
}

pub fn usage(_pid: u32) -> Option<Usage> {
    None
}

pub fn handles(_pid: u32) -> Option<(u64, u64)> {
    None
}

pub fn memory(_pid: u32) -> Option<u64> {
    None
}

pub fn claimed(_pid: u32, _root: u32, _mark: &str) -> bool {
    false
}

pub fn running(pid: u32) -> bool {
    orbweave_sys::process::alive(pid)
}

pub fn load_average() -> Option<[f64; 3]> {
    None
}

pub fn cpu_ticks() -> Option<[u64; 4]> {
    None
}
