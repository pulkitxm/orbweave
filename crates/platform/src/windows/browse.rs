use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;
use webview2_com::Microsoft::Web::WebView2::Win32::{COREWEBVIEW2_PRINT_DIALOG_KIND_SYSTEM, ICoreWebView2_16};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FileOpenDialog, IFileOpenDialog, SEE_MASK_FLAG_NO_UI,
    SHELLEXECUTEINFOW, SIGDN_FILESYSPATH, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{Interface, PCWSTR, Result as WinResult, w};

use super::app::Access;
use super::cdp;
use super::dispatch;
use super::page_download;
use super::strings::{error_text, hstring, take};
use crate::hidden::is_hidden;
use crate::launch::has_scheme;
use crate::page_rules::runs_as_program;
use crate::types::{Reply, WebViewId, WindowId};

fn pick_files(owner: Option<HWND>, multiple: bool) -> WinResult<Vec<PathBuf>> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_NOCHANGEDIR;
        if multiple {
            options |= FOS_ALLOWMULTISELECT;
        }
        dialog.SetOptions(options)?;
        dialog.Show(owner)?;
        let chosen = dialog.GetResults()?;
        (0..chosen.GetCount()?).map(|index| Ok(PathBuf::from(take(chosen.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH)?)))).collect()
    }
}

impl super::App {
    pub fn open_path(&mut self, path: &Path) -> bool {
        if is_hidden() || !path.is_absolute() || !path.is_file() || runs_as_program(path) {
            return false;
        }
        let file = hstring(&path.to_string_lossy());
        let mut request = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI,
            lpVerb: w!("open"),
            lpFile: PCWSTR(file.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..SHELLEXECUTEINFOW::default()
        };
        match unsafe { ShellExecuteExW(&mut request) } {
            Ok(()) => true,
            Err(error) => {
                eprintln!("orbweave-platform: {} was not opened: {}", path.display(), error_text(&error));
                false
            }
        }
    }

    pub fn hard_reload(&mut self, id: WebViewId) {
        if let Access::Live(live) = self.access(id) {
            cdp::fire(&live.webview, "Page.reload", &json!({ "ignoreCache": true }));
        }
    }

    pub fn print(&mut self, id: WebViewId, _window: Option<WindowId>, reply: Reply<()>) {
        if is_hidden() {
            dispatch::fail_later(reply, "printing needs a visible window");
            return;
        }
        match self.access(id) {
            Access::Live(live) => {
                let shown = live
                    .webview
                    .cast::<ICoreWebView2_16>()
                    .and_then(|webview| unsafe { webview.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_SYSTEM) });
                match shown {
                    Ok(()) => dispatch::settle_later(reply, ()),
                    Err(error) => dispatch::fail_later(reply, error_text(&error)),
                }
            }
            Access::Pending => dispatch::fail_later(reply, "the page has not started yet"),
            Access::Gone(error) => dispatch::fail_later(reply, error),
        }
    }

    pub fn start_download(&mut self, id: WebViewId, url: &str) -> bool {
        let Some(store) = self.webviews.get(&id).map(|entry| entry.store).filter(|_| has_scheme(url)) else {
            return false;
        };
        match self.access(id) {
            Access::Live(live) => page_download::begin(&live.webview, store, id, url),
            Access::Pending => {
                let url = url.to_string();
                self.queue(
                    id,
                    Box::new(move |app| {
                        if !app.start_download(id, &url) {
                            super::download::refuse(id, url, "the download could not start".to_string());
                        }
                    }),
                );
                true
            }
            Access::Gone(_) => false,
        }
    }

    pub fn choose_files(&mut self, window: Option<WindowId>, multiple: bool, reply: Box<dyn FnOnce(Vec<PathBuf>)>) {
        if is_hidden() {
            reply(Vec::new());
            return;
        }
        let owner = window.and_then(|window| self.windows.get(&window)).copied();
        dispatch::after(Duration::ZERO, move || reply(pick_files(owner, multiple).unwrap_or_default()));
    }
}
