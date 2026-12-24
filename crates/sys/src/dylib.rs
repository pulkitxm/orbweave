use std::ffi::{CStr, c_char, c_int, c_void};

const RTLD_NOW: c_int = 2;

#[cfg_attr(target_env = "gnu", link(name = "dl"))]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

pub struct Library {
    handle: *mut c_void,
    name: &'static CStr,
}

unsafe impl Send for Library {}
unsafe impl Sync for Library {}

impl Library {
    pub fn open(candidates: &[&'static CStr]) -> Result<Self, String> {
        for name in candidates {
            let handle = unsafe { dlopen(name.as_ptr(), RTLD_NOW) };
            if !handle.is_null() {
                return Ok(Library { handle, name });
            }
        }
        let names: Vec<String> = candidates.iter().map(|c| c.to_string_lossy().into_owned()).collect();
        Err(format!("none of {} could be loaded", names.join(", ")))
    }

    pub unsafe fn symbol<T: Copy>(&self, symbol: &CStr) -> Result<T, String> {
        assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<*mut c_void>());
        let ptr = unsafe { dlsym(self.handle, symbol.as_ptr()) };
        if ptr.is_null() {
            return Err(format!("{} has no symbol {}", self.name.to_string_lossy(), symbol.to_string_lossy()));
        }
        Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&ptr) })
    }
}
