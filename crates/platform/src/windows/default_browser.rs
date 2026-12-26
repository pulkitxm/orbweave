use std::path::Path;

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Shell::{
    AL_EFFECTIVE, ASSOCIATIONTYPE, AT_FILEEXTENSION, AT_URLPROTOCOL, ApplicationAssociationRegistration,
    IApplicationAssociationRegistration, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::w;

use super::registry::{self, SOFTWARE};
use super::strings::{error_text, hstring, take};
use super::taskbar;
use crate::default_browser::{Chosen, Handler, Status};
use crate::registration::{EXTENSIONS, SCHEMES, entries, is_own_class, lasting_exe};

const SHELL_FAILURES: isize = 32;

struct Com(bool);

impl Com {
    fn enter() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub(crate) fn program() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|error| format!("cannot find the orbweave program: {error}"))?;
    Ok(lasting_exe(&exe.to_string_lossy(), |path| Path::new(path).is_file()))
}

fn announce() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

fn register() -> Result<bool, String> {
    let exe = program()?;
    let changed = registry::apply(SOFTWARE, &entries(&exe))?;
    if changed {
        announce();
    }
    taskbar::stamp_shortcuts();
    taskbar::write_tasks(&exe).map_err(|error| format!("the taskbar tasks could not be written: {}", error_text(&error)))?;
    Ok(changed)
}

pub fn status() -> Result<Status, String> {
    let _com = Com::enter();
    let registration: IApplicationAssociationRegistration =
        unsafe { CoCreateInstance(&ApplicationAssociationRegistration, None, CLSCTX_INPROC_SERVER) }.map_err(|error| error_text(&error))?;
    let handler = |kind: &'static str, query: &'static str, scope: ASSOCIATIONTYPE| {
        let app = unsafe { registration.QueryCurrentDefault(&hstring(query), scope, AL_EFFECTIVE) }.ok().map(take);
        Handler { kind, ours: app.as_deref().is_some_and(is_own_class), app }
    };
    let schemes = SCHEMES.iter().map(|scheme| handler(scheme, scheme, AT_URLPROTOCOL));
    let files = EXTENSIONS.iter().map(|(extension, _)| handler(&extension[1..], extension, AT_FILEEXTENSION));
    Ok(Status { registered: registry::holds(SOFTWARE, &entries(&program()?)), handlers: schemes.chain(files).collect() })
}

pub fn choose() -> Result<Chosen, String> {
    let _com = Com::enter();
    register()?;
    let page = w!("ms-settings:defaultapps?registeredAppUser=Orbweave");
    let opened = unsafe { ShellExecuteW(None, w!("open"), page, None, None, SW_SHOWNORMAL) };
    if opened.0 as isize <= SHELL_FAILURES {
        return Err("Windows did not open its default apps page; open Settings, Apps, Default apps".to_string());
    }
    Ok(Chosen::AskedInSettings)
}

pub fn refresh() -> Result<bool, String> {
    let _com = Com::enter();
    register()
}

pub fn remove() -> Result<bool, String> {
    let _com = Com::enter();
    taskbar::remove_tasks();
    let changed = registry::remove(SOFTWARE)?;
    if changed {
        announce();
    }
    Ok(changed)
}
