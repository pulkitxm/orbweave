use std::cell::RefCell;
use std::collections::HashMap;

use webview2_com::GetProcessExtendedInfosCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PROCESS_KIND, COREWEBVIEW2_PROCESS_KIND_RENDERER, ICoreWebView2, ICoreWebView2_2, ICoreWebView2_20,
    ICoreWebView2Environment13, ICoreWebView2FrameInfo2, ICoreWebView2ProcessExtendedInfo, ICoreWebView2ProcessExtendedInfoCollection,
};
use windows::Win32::Foundation::{FILETIME, HANDLE, STILL_ACTIVE};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessId, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::core::{BOOL, Interface, Owned, Result as WinResult};

use super::runtime;
use crate::page_rules::{FrameProcess, file_time_ms, process_of_frame};
use crate::slices::page::PageUsage;
use crate::types::WebViewId;

thread_local! {
    static PROCESSES: RefCell<HashMap<WebViewId, Owned<HANDLE>>> = RefCell::new(HashMap::new());
}

fn frame_process(info: &ICoreWebView2ProcessExtendedInfo) -> WinResult<FrameProcess> {
    let mut pid = 0i32;
    let mut kind = COREWEBVIEW2_PROCESS_KIND::default();
    let mut frames = Vec::new();
    unsafe {
        let process = info.ProcessInfo()?;
        process.ProcessId(&mut pid)?;
        process.Kind(&mut kind)?;
        if kind == COREWEBVIEW2_PROCESS_KIND_RENDERER {
            let collection = info.AssociatedFrameInfos()?;
            let iterator = collection.GetIterator()?;
            let mut present = BOOL::default();
            iterator.HasCurrent(&mut present)?;
            while present.as_bool() {
                let mut id = 0u32;
                iterator.GetCurrent()?.cast::<ICoreWebView2FrameInfo2>()?.FrameId(&mut id)?;
                frames.push(id);
                let mut moved = BOOL::default();
                iterator.MoveNext(&mut moved)?;
                iterator.HasCurrent(&mut present)?;
            }
            drop(iterator);
            drop(collection);
        }
    }
    Ok(FrameProcess { pid: pid.cast_unsigned(), frames })
}

fn frame_processes(infos: &ICoreWebView2ProcessExtendedInfoCollection) -> WinResult<Vec<FrameProcess>> {
    let mut count = 0u32;
    unsafe { infos.Count(&mut count)? };
    (0..count).map(|index| frame_process(&unsafe { infos.GetValueAtIndex(index) }?)).collect()
}

fn remember(id: WebViewId, pid: Option<u32>) {
    let handle = pid.and_then(|pid| unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok());
    PROCESSES.with_borrow_mut(|processes| match handle {
        Some(handle) => processes.insert(id, unsafe { Owned::new(handle) }),
        None => processes.remove(&id),
    });
}

fn request(id: WebViewId, webview: &ICoreWebView2) -> WinResult<()> {
    let mut frame = 0u32;
    unsafe { webview.cast::<ICoreWebView2_20>()?.FrameId(&mut frame)? };
    let environment = unsafe { webview.cast::<ICoreWebView2_2>()?.Environment()? }.cast::<ICoreWebView2Environment13>()?;
    let handler = GetProcessExtendedInfosCompletedHandler::create(Box::new(move |result, infos| {
        let processes = result.ok().and(infos).and_then(|infos| frame_processes(&infos).ok()).unwrap_or_default();
        let pid = process_of_frame(frame, &processes);
        runtime::schedule(move |app| {
            if app.webviews.contains_key(&id) {
                remember(id, pid);
            }
        });
        Ok(())
    }));
    unsafe { environment.GetProcessExtendedInfos(&handler) }
}

pub(crate) fn refresh(id: WebViewId, webview: &ICoreWebView2) {
    if request(id, webview).is_err() {
        forget(id);
    }
}

pub(crate) fn forget(id: WebViewId) {
    PROCESSES.with_borrow_mut(|processes| processes.remove(&id));
}

fn measure(process: HANDLE) -> Option<PageUsage> {
    let mut exit_code = 0u32;
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    unsafe {
        GetExitCodeProcess(process, &mut exit_code).ok()?;
        if exit_code != STILL_ACTIVE.0.cast_unsigned() {
            return None;
        }
        K32GetProcessMemoryInfo(process, (&raw mut memory).cast(), size).ok().ok()?;
        GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user).ok()?;
    }
    let cpu_ms = file_time_ms(kernel.dwHighDateTime, kernel.dwLowDateTime) + file_time_ms(user.dwHighDateTime, user.dwLowDateTime);
    Some(PageUsage { process: unsafe { GetProcessId(process) }, memory_bytes: memory.PrivateUsage as u64, cpu_ms })
}

pub(crate) fn usage(id: WebViewId) -> Option<PageUsage> {
    PROCESSES.with_borrow(|processes| processes.get(&id).and_then(|process| measure(**process)))
}
