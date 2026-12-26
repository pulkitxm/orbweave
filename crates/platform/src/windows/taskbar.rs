use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use windows::Win32::Foundation::{HWND, PROPERTYKEY};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READWRITE};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW, ITaskbarList3, SHStrDupW,
    SetCurrentProcessExplicitAppUserModelID, ShellLink, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TaskbarList,
};
use windows::core::{GUID, Interface, Result as WinResult};

use super::default_browser::program;
use super::strings::hstring;
use crate::default_browser::{APP_ID, APP_NAME};
use crate::registration::icon;
use crate::taskbar_progress::{FULL, Progress, Transfers};
use crate::types::Event;

const APP_USER_MODEL: GUID = GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3);
const RELAUNCH_COMMAND: PROPERTYKEY = PROPERTYKEY { fmtid: APP_USER_MODEL, pid: 2 };
const RELAUNCH_ICON: PROPERTYKEY = PROPERTYKEY { fmtid: APP_USER_MODEL, pid: 3 };
const RELAUNCH_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: APP_USER_MODEL, pid: 4 };
const MODEL_ID: PROPERTYKEY = PROPERTYKEY { fmtid: APP_USER_MODEL, pid: 5 };
const TITLE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9), pid: 2 };
const TASKS: [(&str, &str, &str); 1] = [("New Window", "--new-window", "Open a new Orbweave window")];
const SHORTCUTS: [&str; 3] = [
    r"Microsoft\Windows\Start Menu\Programs\Orbweave.lnk",
    r"Microsoft\Windows\Start Menu\Programs\Scoop Apps\Orbweave.lnk",
    r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\Orbweave.lnk",
];

thread_local! {
    static WINDOWS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
    static BAR: RefCell<Option<ITaskbarList3>> = const { RefCell::new(None) };
    static TRANSFERS: RefCell<Transfers> = RefCell::default();
    static SHOWN: Cell<Progress> = const { Cell::new(Progress::Idle) };
}

pub(crate) fn identify_process() {
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(&hstring(APP_ID)) };
}

fn text(value: &str) -> WinResult<PROPVARIANT> {
    let copy = unsafe { SHStrDupW(&hstring(value))? };
    let mut variant = PROPVARIANT::default();
    let inner = unsafe { &mut *variant.Anonymous.Anonymous };
    inner.vt = VT_LPWSTR;
    inner.Anonymous.pwszVal = copy;
    Ok(variant)
}

fn describe(window: HWND, exe: &str) -> WinResult<()> {
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(window)? };
    let command = format!("\"{exe}\"");
    for (key, value) in [(RELAUNCH_COMMAND, command.as_str()), (RELAUNCH_NAME, APP_NAME), (RELAUNCH_ICON, &icon(exe)), (MODEL_ID, APP_ID)] {
        unsafe { store.SetValue(&key, &text(value)?)? };
    }
    unsafe { store.Commit() }
}

pub(crate) fn adopt(window: HWND) {
    if crate::hidden::is_hidden() {
        return;
    }
    if let Ok(exe) = program() {
        let _ = describe(window, &exe);
    }
    WINDOWS.with_borrow_mut(|windows| windows.push(window));
    show(window, SHOWN.get());
}

pub(crate) fn release(window: HWND) {
    WINDOWS.with_borrow_mut(|windows| windows.retain(|other| *other != window));
    if let Ok(store) = unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(window) } {
        for key in [RELAUNCH_COMMAND, RELAUNCH_NAME, RELAUNCH_ICON, MODEL_ID] {
            let _ = unsafe { store.SetValue(&key, &PROPVARIANT::default()) };
        }
    }
}

fn bar() -> Option<ITaskbarList3> {
    BAR.with_borrow_mut(|bar| {
        if bar.is_none() {
            let created: Option<ITaskbarList3> = unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) }.ok();
            *bar = created.filter(|bar| unsafe { bar.HrInit() }.is_ok());
        }
        bar.clone()
    })
}

fn show(window: HWND, progress: Progress) {
    if progress == Progress::Idle && BAR.with_borrow(Option::is_none) {
        return;
    }
    let Some(bar) = bar() else {
        return;
    };
    let _ = match progress {
        Progress::Idle => unsafe { bar.SetProgressState(window, TBPF_NOPROGRESS) },
        Progress::Unknown => unsafe { bar.SetProgressState(window, TBPF_INDETERMINATE) },
        Progress::Share(share) => unsafe {
            bar.SetProgressState(window, TBPF_NORMAL).and_then(|()| bar.SetProgressValue(window, share, FULL))
        },
    };
}

pub(crate) fn observe(event: &Event) {
    let progress = TRANSFERS.with_borrow_mut(|transfers| {
        match event {
            Event::DownloadStarted { id, .. } => transfers.started(*id),
            Event::DownloadProgress { id, received, total } => transfers.moved(*id, *received, *total),
            Event::DownloadFinished { id, error, .. } => transfers.finished(*id, error.is_some()),
            _ => return None,
        }
        Some(transfers.progress())
    });
    let Some(progress) = progress.filter(|progress| SHOWN.replace(*progress) != *progress) else {
        return;
    };
    for window in WINDOWS.with_borrow(Clone::clone) {
        show(window, progress);
    }
}

fn task(exe: &str, (title, arguments, description): (&str, &str, &str)) -> WinResult<IShellLinkW> {
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    unsafe {
        link.SetPath(&hstring(exe))?;
        link.SetArguments(&hstring(arguments))?;
        link.SetDescription(&hstring(description))?;
        link.SetIconLocation(&hstring(exe), 0)?;
    }
    let store: IPropertyStore = link.cast()?;
    unsafe {
        store.SetValue(&TITLE, &text(title)?)?;
        store.Commit()?;
    }
    Ok(link)
}

pub(crate) fn write_tasks(exe: &str) -> WinResult<()> {
    let list: ICustomDestinationList = unsafe { CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)? };
    let tasks: IObjectCollection = unsafe { CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)? };
    for spec in TASKS {
        unsafe { tasks.AddObject(&task(exe, spec)?)? };
    }
    let mut slots = 0u32;
    unsafe {
        list.SetAppID(&hstring(APP_ID))?;
        let _removed: IObjectArray = list.BeginList(&mut slots)?;
        list.AddUserTasks(&tasks.cast::<IObjectArray>()?)?;
        list.CommitList()
    }
}

pub(crate) fn remove_tasks() {
    let list: WinResult<ICustomDestinationList> = unsafe { CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER) };
    if let Ok(list) = list {
        let _ = unsafe { list.DeleteList(&hstring(APP_ID)) };
    }
}

fn stamp(path: &std::path::Path) -> WinResult<()> {
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    let file: IPersistFile = link.cast()?;
    let name = hstring(&path.to_string_lossy());
    unsafe { file.Load(&name, STGM_READWRITE)? };
    let store: IPropertyStore = link.cast()?;
    if unsafe { store.GetValue(&MODEL_ID)? }.to_string() == APP_ID {
        return Ok(());
    }
    unsafe {
        store.SetValue(&MODEL_ID, &text(APP_ID)?)?;
        store.Commit()?;
        file.Save(&name, true)
    }
}

pub(crate) fn stamp_shortcuts() {
    let Some(roaming) = std::env::var_os("APPDATA").map(PathBuf::from) else {
        return;
    };
    for path in SHORTCUTS.iter().map(|shortcut| roaming.join(shortcut)).filter(|path| path.is_file()) {
        let _ = stamp(&path);
    }
}
