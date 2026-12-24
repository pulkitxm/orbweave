use std::ffi::c_void;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const CLSID_NETWORK_LIST_MANAGER: Guid = Guid(0xDCB0_0C01, 0x570F, 0x4A9B, [0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B]);
const IID_INETWORK_COST_MANAGER: Guid = Guid(0xDCB0_0008, 0x570F, 0x4A9B, [0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B]);
const CLSCTX_ALL: u32 = 0x17;
const COINIT_MULTITHREADED: u32 = 0;
const COST_UNRESTRICTED: u32 = 0x1;
const COST_OVERDATALIMIT: u32 = 0x1_0000;
const COST_ROAMING: u32 = 0x4_0000;
const COST_UNKNOWN: u32 = 0;

#[repr(C)]
struct CostManagerVtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_cost: unsafe extern "system" fn(*mut c_void, *mut u32, *const c_void) -> i32,
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, context: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
}

pub fn cost_is_metered(cost: u32) -> Option<bool> {
    if cost == COST_UNKNOWN {
        return None;
    }
    Some(cost & COST_UNRESTRICTED == 0 || cost & (COST_ROAMING | COST_OVERDATALIMIT) != 0)
}

pub fn metered() -> Option<bool> {
    unsafe {
        let init = CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED);
        let mut object: *mut c_void = std::ptr::null_mut();
        let created =
            CoCreateInstance(&CLSID_NETWORK_LIST_MANAGER, std::ptr::null_mut(), CLSCTX_ALL, &IID_INETWORK_COST_MANAGER, &mut object);
        let answer = if created >= 0 && !object.is_null() {
            let vtbl = &**object.cast::<*const CostManagerVtbl>();
            let mut cost = 0u32;
            let status = (vtbl.get_cost)(object, &mut cost, std::ptr::null());
            (vtbl.release)(object);
            if status >= 0 { cost_is_metered(cost) } else { None }
        } else {
            None
        };
        if init >= 0 {
            CoUninitialize();
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cost_flags_map_to_metered() {
        assert_eq!(cost_is_metered(COST_UNRESTRICTED), Some(false));
        assert_eq!(cost_is_metered(0x2), Some(true));
        assert_eq!(cost_is_metered(0x4), Some(true));
        assert_eq!(cost_is_metered(COST_UNRESTRICTED | COST_ROAMING), Some(true));
        assert_eq!(cost_is_metered(COST_UNKNOWN), None);
    }
}
