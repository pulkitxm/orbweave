use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog,
    IFileDialog, IFileOpenDialog, IFileSaveDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, Interface, PCWSTR, Result as WinResult};

use super::dispatch;
use super::runtime;
use super::strings::{error_text, hstring, take};
use crate::hidden::is_hidden;
use crate::pick::{FileType, Pick};
use crate::types::{Reply, WindowId};

struct Open {
    id: usize,
    owner: Option<HWND>,
    dialog: Option<IFileDialog>,
}

thread_local! {
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<usize> = const { Cell::new(0) };
}

pub(crate) fn dismiss_window(owner: HWND) {
    let gone: Vec<Open> = OPEN.with_borrow_mut(|open| open.extract_if(.., |entry| entry.owner == Some(owner)).collect());
    for dialog in gone.into_iter().filter_map(|entry| entry.dialog) {
        let _ = unsafe { dialog.Close(ERROR_CANCELLED.to_hresult()) };
    }
}

fn path_of(item: &IShellItem) -> WinResult<PathBuf> {
    Ok(PathBuf::from(take(unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }?)))
}

fn offer_types(dialog: &IFileDialog, types: &[FileType]) -> WinResult<()> {
    if types.is_empty() {
        return Ok(());
    }
    let pattern = |kind: &FileType| kind.extensions.iter().map(|extension| format!("*.{extension}")).collect::<Vec<_>>().join(";");
    let texts: Vec<(HSTRING, HSTRING)> = types.iter().map(|kind| (hstring(&kind.name), hstring(&pattern(kind)))).collect();
    let specs: Vec<COMDLG_FILTERSPEC> =
        texts.iter().map(|(name, spec)| COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }).collect();
    unsafe { dialog.SetFileTypes(&specs) }
}

fn prepare(pick: &Pick) -> WinResult<IFileDialog> {
    unsafe {
        let dialog: IFileDialog = match pick {
            Pick::Save { .. } => CoCreateInstance::<_, IFileSaveDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?.cast()?,
            _ => CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?.cast()?,
        };
        let options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR;
        dialog.SetOptions(match pick {
            Pick::Folder { .. } => options | FOS_PICKFOLDERS,
            Pick::Files { multiple: true, .. } => options | FOS_FILEMUSTEXIST | FOS_ALLOWMULTISELECT,
            Pick::Files { multiple: false, .. } => options | FOS_FILEMUSTEXIST,
            Pick::Save { .. } => options,
        })?;
        if let Some(start) = pick.start()
            && let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(&hstring(&start.to_string_lossy()), None)
        {
            dialog.SetFolder(&folder)?;
        }
        offer_types(&dialog, pick.types())?;
        if let Pick::Save { suggested, .. } = pick {
            if let Some(name) = pick.name() {
                dialog.SetFileName(&hstring(&name))?;
            }
            if let Some(extension) = suggested.extension() {
                dialog.SetDefaultExtension(&hstring(&extension.to_string_lossy()))?;
            }
        }
        Ok(dialog)
    }
}

fn picked(dialog: &IFileDialog, pick: &Pick) -> WinResult<Vec<PathBuf>> {
    unsafe {
        if !matches!(pick, Pick::Files { .. }) {
            return Ok(vec![path_of(&dialog.GetResult()?)?]);
        }
        let chosen = dialog.cast::<IFileOpenDialog>()?.GetResults()?;
        (0..chosen.GetCount()?).map(|index| path_of(&chosen.GetItemAt(index)?)).collect()
    }
}

fn show(id: usize, owner: Option<HWND>, pick: &Pick) -> WinResult<Vec<PathBuf>> {
    let dialog = prepare(pick)?;
    let wanted = OPEN
        .with_borrow_mut(|open| open.iter_mut().find(|entry| entry.id == id).map(|entry| entry.dialog = Some(dialog.clone())).is_some());
    if !wanted {
        return Ok(Vec::new());
    }
    match unsafe { dialog.Show(owner) } {
        Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => Ok(Vec::new()),
        shown => shown.and_then(|()| picked(&dialog, pick)),
    }
}

impl super::App {
    pub fn pick(&mut self, window: Option<WindowId>, pick: Pick, reply: Reply<Vec<PathBuf>>) {
        if is_hidden() {
            return dispatch::fail_later(reply, pick.needs("a visible window"));
        }
        let owner = window.and_then(|window| self.windows.get(&window)).copied();
        let id = NEXT.get();
        NEXT.set(id + 1);
        OPEN.with_borrow_mut(|open| open.push(Open { id, owner, dialog: None }));
        dispatch::after(Duration::ZERO, move || {
            let paths = show(id, owner, &pick).map_err(|error| error_text(&error));
            OPEN.with_borrow_mut(|open| open.retain(|entry| entry.id != id));
            runtime::schedule(move |app| reply(app, paths));
        });
    }
}
