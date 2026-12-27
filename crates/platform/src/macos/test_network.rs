use std::ffi::{CString, c_char};

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Sel};
use objc2::sel;
use objc2_foundation::NSArray;
use objc2_web_kit::WKWebsiteDataStore;
use serde_json::Value;

const VARIABLE: &str = "ORBWEAVE_TEST_NETWORK";

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_endpoint_create_host(host: *const c_char, port: *const c_char) -> *mut AnyObject;
    fn nw_proxy_config_create_http_connect(proxy: *mut AnyObject, tls: *mut AnyObject) -> *mut AnyObject;
}

fn plan() -> Value {
    let value = std::env::var(VARIABLE).ok().filter(|_| cfg!(debug_assertions));
    value.and_then(|value| serde_json::from_str(&value).ok()).unwrap_or_default()
}

fn proxy(address: &str) -> Option<Retained<AnyObject>> {
    let (host, port) = address.strip_prefix("http://")?.split_once(':')?;
    let (host, port) = (CString::new(host).ok()?, CString::new(port).ok()?);
    unsafe {
        let endpoint = Retained::from_raw(nw_endpoint_create_host(host.as_ptr(), port.as_ptr()))?;
        Retained::from_raw(nw_proxy_config_create_http_connect(Retained::as_ptr(&endpoint).cast_mut(), std::ptr::null_mut()))
    }
}

pub(crate) fn apply(store: &WKWebsiteDataStore) {
    if let Some(proxy) = plan()["proxy"].as_str().and_then(proxy) {
        let proxies = NSArray::from_retained_slice(&[proxy]);
        let _: () = unsafe { msg_send![store, setProxyConfigurations: &*proxies] };
    }
}

pub(crate) fn trusts(host: &str) -> bool {
    plan()["trust"].get(host).is_some()
}

pub(crate) unsafe fn credential(trust: *mut AnyObject) -> *mut AnyObject {
    let Some(class) = AnyClass::get(c"NSURLCredential").filter(|_| !trust.is_null()) else {
        return std::ptr::null_mut();
    };
    let send = unsafe {
        std::mem::transmute::<
            unsafe extern "C-unwind" fn(),
            unsafe extern "C-unwind" fn(*const AnyClass, Sel, *mut AnyObject) -> *mut AnyObject,
        >(objc2::ffi::objc_msgSend)
    };
    unsafe { send(class, sel!(credentialForTrust:), trust) }
}
