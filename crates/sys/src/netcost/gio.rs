use std::ffi::{c_int, c_void};
use std::sync::OnceLock;

use crate::dylib::Library;

struct Api {
    get_default: unsafe extern "C" fn() -> *mut c_void,
    get_metered: unsafe extern "C" fn(*mut c_void) -> c_int,
    _library: Library,
}

fn load() -> Result<Api, String> {
    let library = Library::open(&[c"libgio-2.0.so.0", c"libgio-2.0.so"])?;
    unsafe {
        Ok(Api {
            get_default: library.symbol(c"g_network_monitor_get_default")?,
            get_metered: library.symbol(c"g_network_monitor_get_network_metered")?,
            _library: library,
        })
    }
}

pub fn metered() -> Option<bool> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    let api = API.get_or_init(load).as_ref().ok()?;
    let monitor = unsafe { (api.get_default)() };
    if monitor.is_null() {
        return None;
    }
    Some(unsafe { (api.get_metered)(monitor) } != 0)
}
