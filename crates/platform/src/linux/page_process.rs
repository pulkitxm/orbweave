use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, c_int};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::OnceLock;

use super::ffi::{GError, Ptr, connect, cstring, g_error_free, g_object_unref, webkit_web_context_get_default};
use super::ffi_env::g_variant_new_uint32;
use super::ffi_page::{
    g_unix_fd_list_get, webkit_user_message_get_fd_list, webkit_user_message_new, webkit_web_context_send_message_to_all_extensions,
    webkit_web_context_set_web_process_extensions_directory, webkit_web_context_set_web_process_extensions_initialization_user_data,
    webkit_web_view_send_message_to_page, webkit_web_view_send_message_to_page_finish,
};
use super::private::private_dir;
use super::registry::id_from;
use crate::Protections;
use crate::slices::page::PageUsage;
use crate::types::WebViewId;

const EXTENSION: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/web_process_extension.so"));
const EXTENSION_FILE: &str = "orbweave.so";
const IDENTIFY: &CStr = c"orbweave.identify";
const PRIVACY: &CStr = c"orbweave.privacy";
const SEND_PRIVACY_SIGNAL: u32 = 1;
const SEPARATE_CACHES: u32 = 2;
const TRIM_REFERRER: u32 = 4;
const REFUSE_PLANTED_SIGN_INS: u32 = 8;
const LOAD_COMMITTED: c_int = 2;
const SC_CLK_TCK: c_int = 2;
const USER_TICKS: usize = 11;

unsafe extern "C" {
    fn sysconf(name: c_int) -> std::ffi::c_long;
}

struct PageProcess {
    request: u64,
    process: Option<OwnedFd>,
}

#[derive(Default)]
struct Processes {
    last_request: u64,
    pages: HashMap<WebViewId, PageProcess>,
}

thread_local! {
    static PROCESSES: RefCell<Processes> = RefCell::default();
    static ANNOUNCED: Cell<u32> = const { Cell::new(0) };
}

fn write_extension() -> std::io::Result<std::path::PathBuf> {
    let dir = orbweave_sys::paths::data_dir().join("web-process");
    private_dir(&dir)?;
    let file = dir.join(EXTENSION_FILE);
    if std::fs::read(&file).ok().as_deref() != Some(EXTENSION) {
        orbweave_sys::paths::write_atomic(&file, EXTENSION)?;
    }
    Ok(dir)
}

pub(crate) fn install(context: Ptr) {
    match write_extension() {
        Ok(dir) => {
            let dir = cstring(&dir.to_string_lossy());
            unsafe { webkit_web_context_set_web_process_extensions_directory(context, dir.as_ptr()) };
            connect(context, c"initialize-web-process-extensions", on_process_starts as Ptr, std::ptr::null_mut());
        }
        Err(error) => eprintln!(
            "orbweave-platform: page memory is not measured and requests are not protected, the web process extension was not written: {error}"
        ),
    }
}

fn request_protections(protections: Protections) -> u32 {
    let wanted = |protection: bool, flag: u32| if protection { flag } else { 0 };
    wanted(protections.global_privacy_control, SEND_PRIVACY_SIGNAL)
        | wanted(protections.separate_caches, SEPARATE_CACHES)
        | wanted(protections.trim_referrer, TRIM_REFERRER)
        | wanted(protections.block_third_party_cookies, REFUSE_PLANTED_SIGN_INS)
}

unsafe extern "C" fn on_process_starts(context: Ptr, _data: Ptr) {
    let wanted = request_protections(crate::protections());
    unsafe { webkit_web_context_set_web_process_extensions_initialization_user_data(context, g_variant_new_uint32(wanted)) };
}

pub(crate) fn protect_requests() {
    let wanted = request_protections(crate::protections());
    if ANNOUNCED.replace(wanted) != wanted {
        unsafe {
            let message = webkit_user_message_new(PRIVACY.as_ptr(), g_variant_new_uint32(wanted));
            webkit_web_context_send_message_to_all_extensions(webkit_web_context_get_default(), message);
        }
    }
}

pub(crate) fn connect_view(view: Ptr, data: Ptr) {
    connect(view, c"load-changed", on_load_changed as Ptr, data);
}

unsafe extern "C" fn on_load_changed(view: Ptr, event: c_int, data: Ptr) {
    if event == LOAD_COMMITTED {
        identify(view, id_from(data));
    }
}

fn identify(view: Ptr, id: WebViewId) {
    let request = PROCESSES.with_borrow_mut(|processes| {
        processes.last_request += 1;
        processes.pages.insert(id, PageProcess { request: processes.last_request, process: None });
        processes.last_request
    });
    let context = Box::into_raw(Box::new((id, request))).cast();
    let null = std::ptr::null_mut();
    unsafe {
        let message = webkit_user_message_new(IDENTIFY.as_ptr(), null);
        webkit_web_view_send_message_to_page(view, message, null, Some(on_identified), context);
    }
}

unsafe extern "C" fn on_identified(view: Ptr, result: Ptr, data: Ptr) {
    let (id, request) = *unsafe { Box::from_raw(data.cast::<(WebViewId, u64)>()) };
    let process = received_process(view, result);
    let alive = process.is_some();
    let latest = PROCESSES.with_borrow_mut(|processes| {
        let page = processes.pages.get_mut(&id).filter(|page| page.request == request);
        page.map(|page| page.process = process).is_some()
    });
    if latest {
        super::asked::page_answers(view, id, alive);
    }
}

fn received_process(view: Ptr, result: Ptr) -> Option<OwnedFd> {
    let mut error: *mut GError = std::ptr::null_mut();
    let mut process = -1;
    unsafe {
        let reply = webkit_web_view_send_message_to_page_finish(view, result, &mut error);
        if !reply.is_null() {
            let fds = webkit_user_message_get_fd_list(reply);
            if !fds.is_null() {
                process = g_unix_fd_list_get(fds, 0, &mut error);
            }
            g_object_unref(reply);
        }
        if !error.is_null() {
            g_error_free(error);
        }
    }
    (process >= 0).then(|| unsafe { OwnedFd::from_raw_fd(process) })
}

pub(crate) fn forget(id: WebViewId) {
    PROCESSES.with_borrow_mut(|processes| processes.pages.remove(&id));
}

fn parse_pidfd(fdinfo: &str) -> Option<u32> {
    fdinfo.lines().find_map(|line| line.strip_prefix("Pid:"))?.trim().parse().ok().filter(|pid| *pid > 0)
}

fn parse_memory(smaps_rollup: &str) -> Option<u64> {
    let kilobytes: u64 = smaps_rollup.lines().find_map(|line| line.strip_prefix("Pss:"))?.trim().strip_suffix(" kB")?.parse().ok()?;
    kilobytes.checked_mul(1024)
}

fn parse_cpu_ms(stat: &str, ticks_per_second: u64) -> Option<u64> {
    let after_name = &stat[stat.rfind(')')? + 1..];
    let mut ticks = after_name.split_whitespace().skip(USER_TICKS).map(str::parse::<u64>);
    let spent = ticks.next()?.ok()?.checked_add(ticks.next()?.ok()?)?;
    spent.checked_mul(1000)?.checked_div(ticks_per_second)
}

fn ticks_per_second() -> u64 {
    static TICKS: OnceLock<u64> = OnceLock::new();
    *TICKS.get_or_init(|| u64::try_from(unsafe { sysconf(SC_CLK_TCK) }).unwrap_or(0))
}

fn pid_of(process: &OwnedFd) -> Option<u32> {
    parse_pidfd(&std::fs::read_to_string(format!("/proc/self/fdinfo/{}", process.as_raw_fd())).ok()?)
}

fn measure(process: &OwnedFd) -> Option<PageUsage> {
    let pid = pid_of(process)?;
    let read = |file: &str| std::fs::read(format!("/proc/{pid}/{file}")).ok().map(|text| String::from_utf8_lossy(&text).into_owned());
    let usage = PageUsage {
        process: pid,
        memory_bytes: parse_memory(&read("smaps_rollup")?)?,
        cpu_ms: parse_cpu_ms(&read("stat")?, ticks_per_second())?,
    };
    (pid_of(process) == Some(pid)).then_some(usage)
}

pub(crate) fn may_share(id: WebViewId, other: WebViewId) -> bool {
    PROCESSES.with_borrow(|processes| {
        let own = processes.pages.get(&id).and_then(|page| page.process.as_ref());
        processes.pages.get(&other).is_some_and(|page| match (own, &page.process) {
            (Some(own), Some(other)) => pid_of(own).is_some_and(|own| pid_of(other) == Some(own)),
            _ => true,
        })
    })
}

pub(crate) fn usage(id: WebViewId) -> Option<PageUsage> {
    PROCESSES.with_borrow(|processes| processes.pages.get(&id)?.process.as_ref().and_then(measure))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_handle_names_a_live_process_only() {
        assert_eq!(parse_pidfd("pos:\t0\nflags:\t02000002\nmnt_id:\t16\nino:\t912\nPid:\t4321\nNSpid:\t4321\t2\n"), Some(4321));
        assert_eq!(parse_pidfd("pos:\t0\nPid:\t-1\nNSpid:\t-1\n"), None);
        assert_eq!(parse_pidfd("pos:\t0\nPid:\t0\nNSpid:\t0\n"), None);
        assert_eq!(parse_pidfd("pos:\t0\nNSpid:\t77\n"), None);
        assert_eq!(parse_pidfd(""), None);
    }

    #[test]
    fn memory_is_the_proportional_share() {
        let rollup = "55d0c0000000-7ffd1c9f2000 ---p 00000000 00:00 0                  [rollup]\n\
            Rss:              184320 kB\nPss:               98304 kB\nPss_Dirty:         70000 kB\nPss_Anon:          65000 kB\n\
            Shared_Clean:      90000 kB\nSwap:                  0 kB\nSwapPss:               0 kB\n";
        assert_eq!(parse_memory(rollup), Some(98304 * 1024));
        assert_eq!(parse_memory("Pss_Anon:          65000 kB\n"), None);
        assert_eq!(parse_memory("Pss:               lots kB\n"), None);
        assert_eq!(parse_memory(""), None);
    }

    #[test]
    fn cpu_time_adds_user_and_system_ticks_whatever_the_name() {
        let line =
            "4321 (WebKit (Web) Pro) S 4300 4321 4321 0 -1 4194560 9000 11 22 33 250 50 7 8 20 0 40 0 123456 99999744 24576 184467\n";
        assert_eq!(parse_cpu_ms(line, 100), Some(3000));
        assert_eq!(parse_cpu_ms(line, 1000), Some(300));
        assert_eq!(parse_cpu_ms(line, 0), None);
        assert_eq!(parse_cpu_ms("4321 (WebKitWebProces) S 4300 4321", 100), None);
        assert_eq!(parse_cpu_ms("4321 WebKitWebProces", 100), None);
        assert_eq!(parse_cpu_ms("", 100), None);
    }
}
