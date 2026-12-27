use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    CreateRoundRectRgn, CreateSolidBrush, DeleteObject, FillRect, GetMonitorInfoW, HBRUSH, HDC, HGDIOBJ, InvalidateRect,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, SetWindowRgn,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, GWL_STYLE, GWLP_USERDATA, GetClientRect,
    GetWindowLongPtrW, GetWindowPlacement, HTCAPTION, HWND_TOP, IDC_ARROW, IsIconic, LoadCursorW, LoadIconW, MA_NOACTIVATE, MINMAXINFO,
    PostMessageW, RegisterClassExW, SW_HIDE, SW_MAXIMIZE, SW_RESTORE, SW_SHOWNA, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPlacement, SetWindowPos,
    ShowWindow, WA_INACTIVE, WINDOW_EX_STYLE, WINDOWPLACEMENT, WM_ACTIVATE, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_MOUSEACTIVATE, WM_MOVE, WM_NCCREATE, WM_NCDESTROY, WM_NCLBUTTONDOWN, WM_QUERYENDSESSION, WM_SETFOCUS,
    WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOMMAND, WNDCLASSEXW, WNDPROC, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows::core::{BOOL, PCWSTR, w};

use super::menu;
use super::runtime;
use super::strings::wide;
use super::taskbar;
use crate::types::{Corners, Event, Rect, WindowId, WindowOptions};

pub(crate) const HOST_ORIGIN: i32 = -30000;
const DEFAULT_SIZE: (f64, f64) = (1280.0, 800.0);
const BASE_DPI: f64 = 96.0;
const APP_ICON: PCWSTR = PCWSTR(std::ptr::without_provenance(1));
const DARK_BACKGROUND: u32 = 0x0013_1111;
const LIGHT_BACKGROUND: u32 = 0x00FF_FFFF;
const BACKDROP_CHOSEN: u32 = 1 << 24;

thread_local! {
    static CHOSEN: Cell<Option<bool>> = const { Cell::new(None) };
    static DARK: Cell<Option<bool>> = const { Cell::new(None) };
}

struct WindowData {
    id: WindowId,
    min_size: (f64, f64),
    restore: RefCell<Option<(isize, WINDOWPLACEMENT)>>,
}

pub(crate) fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None) }.map(|module| HINSTANCE(module.0)).unwrap_or_default()
}

pub(crate) fn register_class(name: PCWSTR, procedure: WNDPROC, redraw: bool) -> Result<(), String> {
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: if redraw { CS_HREDRAW | CS_VREDRAW } else { Default::default() },
        lpfnWndProc: procedure,
        hInstance: instance(),
        hIcon: unsafe { LoadIconW(Some(instance()), APP_ICON) }.unwrap_or_default(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        hbrBackground: HBRUSH::default(),
        lpszClassName: name,
        ..Default::default()
    };
    if unsafe { RegisterClassExW(&class) } == 0 && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
        return Err(format!("could not register window class: {:?}", unsafe { GetLastError() }));
    }
    Ok(())
}

pub(crate) fn register_classes() -> Result<(), String> {
    register_class(w!("OrbweaveWindow"), Some(window_proc), true)?;
    register_class(w!("OrbweaveHost"), Some(host_proc), false)?;
    register_class(w!("OrbweaveView"), Some(view_proc), false)
}

pub(crate) fn scale_of(hwnd: HWND) -> f64 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { system_scale() } else { f64::from(dpi) / BASE_DPI }
}

pub(crate) fn system_scale() -> f64 {
    f64::from(unsafe { GetDpiForSystem() }.max(1)) / BASE_DPI
}

pub(crate) fn to_pixels(value: f64, scale: f64) -> i32 {
    (value * scale).round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

pub(crate) fn client_size(hwnd: HWND) -> (f64, f64) {
    let mut rect = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rect) }.is_err() {
        return (0.0, 0.0);
    }
    let scale = scale_of(hwnd);
    (f64::from(rect.right - rect.left) / scale, f64::from(rect.bottom - rect.top) / scale)
}

pub(crate) fn place(hwnd: HWND, frame: Rect) {
    let scale = scale_of(hwnd);
    let width = to_pixels(frame.width.max(0.0), scale);
    let height = to_pixels(frame.height.max(0.0), scale);
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            to_pixels(frame.x, scale),
            to_pixels(frame.y, scale),
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
    };
}

pub(crate) fn round_corners(view: HWND, radius: f64, corners: Corners) {
    let size = pixel_size(view);
    let round = to_pixels(radius, scale_of(view)) * 2;
    let top = match corners {
        Corners::All => 0,
        Corners::Bottom => -round,
    };
    unsafe {
        let region = (round > 0).then(|| CreateRoundRectRgn(0, top, size.right + 1, size.bottom + 1, round, round));
        SetWindowRgn(view, region, true);
    }
}

pub(crate) fn pixel_size(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rect) };
    rect
}

pub(crate) fn raise(hwnd: HWND) {
    let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
}

pub(crate) fn show(hwnd: HWND, visible: bool) {
    let _ = unsafe { ShowWindow(hwnd, if visible { SW_SHOWNA } else { SW_HIDE }) };
}

fn data(hwnd: HWND) -> Option<&'static WindowData> {
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const WindowData;
    unsafe { raw.as_ref() }
}

fn window_id(hwnd: HWND) -> Option<WindowId> {
    data(hwnd).map(|data| data.id)
}

pub(crate) fn build_window(id: WindowId, options: &WindowOptions) -> Result<HWND, String> {
    let scale = system_scale();
    let hidden = crate::hidden::is_hidden();
    let (x, y, width, height) = match options.frame {
        Some(frame) => {
            (to_pixels(frame.x, scale), to_pixels(frame.y, scale), to_pixels(frame.width, scale), to_pixels(frame.height, scale))
        }
        None => (CW_USEDEFAULT, CW_USEDEFAULT, to_pixels(DEFAULT_SIZE.0, scale), to_pixels(DEFAULT_SIZE.1, scale)),
    };
    let (x, y, extended) =
        if hidden { (HOST_ORIGIN, HOST_ORIGIN, WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) } else { (x, y, WINDOW_EX_STYLE::default()) };
    let data = Box::into_raw(Box::new(WindowData { id, min_size: options.min_size, restore: RefCell::new(None) }));
    let title = wide(&options.title);
    let created = unsafe {
        CreateWindowExW(
            extended,
            w!("OrbweaveWindow"),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(instance()),
            Some(data as *const _),
        )
    };
    let hwnd = match created {
        Ok(hwnd) => hwnd,
        Err(error) => {
            drop(unsafe { Box::from_raw(data) });
            return Err(format!("could not create window: {error}"));
        }
    };
    apply_theme(hwnd, is_dark());
    menu::attach(hwnd);
    taskbar::adopt(hwnd);
    let _ = unsafe { ShowWindow(hwnd, if hidden { SW_SHOWNOACTIVATE } else { SW_SHOWNORMAL }) };
    Ok(hwnd)
}

pub(crate) fn build_host(width: f64, height: f64) -> Result<HWND, String> {
    let scale = system_scale();
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("OrbweaveHost"),
            w!(""),
            WS_POPUP | WS_CLIPCHILDREN,
            HOST_ORIGIN,
            HOST_ORIGIN,
            to_pixels(width, scale),
            to_pixels(height, scale),
            None,
            None,
            Some(instance()),
            None,
        )
    }
    .map_err(|error| format!("could not create host: {error}"))?;
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    Ok(hwnd)
}

pub(crate) fn build_view(parent: HWND, frame: Rect) -> Result<HWND, String> {
    let scale = scale_of(parent);
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("OrbweaveView"),
            w!(""),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
            to_pixels(frame.x, scale),
            to_pixels(frame.y, scale),
            to_pixels(frame.width.max(0.0), scale),
            to_pixels(frame.height.max(0.0), scale),
            Some(parent),
            None,
            Some(instance()),
            None,
        )
    }
    .map_err(|error| format!("could not create web view container: {error}"))
}

pub(crate) fn is_dark() -> bool {
    if let Some(dark) = CHOSEN.get() {
        return dark;
    }
    let mut value = 1u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    status.is_ok() && value == 0
}

pub(crate) fn apply_theme(hwnd: HWND, dark: bool) {
    let flag = BOOL::from(dark);
    let _ =
        unsafe { DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const flag).cast(), std::mem::size_of::<BOOL>() as u32) };
}

pub(crate) fn chosen_mode() -> Option<bool> {
    CHOSEN.get()
}

pub(crate) fn choose_mode(dark: Option<bool>) {
    CHOSEN.set(dark);
    report_theme();
}

pub(crate) fn report_theme() {
    let dark = is_dark();
    if DARK.replace(Some(dark)) != Some(dark) {
        runtime::emit(Event::ThemeChanged { dark });
        runtime::schedule(move |app| app.apply_theme(dark));
    }
}

fn theme_background() -> u32 {
    if DARK.get().unwrap_or_else(is_dark) { DARK_BACKGROUND } else { LIGHT_BACKGROUND }
}

pub(crate) fn backdrop(view: HWND) -> Option<[u8; 3]> {
    let kept = u32::try_from(unsafe { GetWindowLongPtrW(view, GWLP_USERDATA) }).ok()?;
    let [_, blue, green, red] = kept.checked_sub(BACKDROP_CHOSEN)?.to_be_bytes();
    Some([red, green, blue])
}

pub(crate) fn set_backdrop(view: HWND, color: Option<[u8; 3]>) {
    let kept = color.map_or(0, |[red, green, blue]| BACKDROP_CHOSEN + u32::from_be_bytes([0, blue, green, red]));
    unsafe {
        SetWindowLongPtrW(view, GWLP_USERDATA, kept as isize);
        let _ = InvalidateRect(Some(view), None, true);
    }
}

fn view_background(view: HWND) -> u32 {
    backdrop(view).map_or_else(theme_background, |[red, green, blue]| u32::from_be_bytes([0, blue, green, red]))
}

fn paint_background(hwnd: HWND, hdc: HDC, color: u32) {
    let mut rect = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rect) };
    let brush = unsafe { CreateSolidBrush(COLORREF(color)) };
    unsafe {
        FillRect(hdc, &rect, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
}

pub(crate) fn set_fullscreen(hwnd: HWND, on: bool) {
    let Some(data) = data(hwnd) else {
        return;
    };
    let restore = data.restore.borrow_mut().take();
    match (on, restore) {
        (true, None) => {
            let mut placement = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = unsafe { GetWindowPlacement(hwnd, &mut placement) };
            let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
            let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
                return;
            }
            let bounds = info.rcMonitor;
            unsafe {
                SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN).0 as isize);
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOP),
                    bounds.left,
                    bounds.top,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                    SWP_FRAMECHANGED | SWP_NOOWNERZORDER,
                );
            }
            data.restore.replace(Some((style, placement)));
        }
        (false, Some((style, placement))) => unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, style);
            let _ = SetWindowPlacement(hwnd, &placement);
            let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER);
        },
        (_, restore) => {
            data.restore.replace(restore);
        }
    }
}

pub(crate) fn is_fullscreen(hwnd: HWND) -> bool {
    data(hwnd).is_some_and(|data| data.restore.borrow().is_some())
}

pub(crate) fn toggle_maximized(hwnd: HWND) {
    let mut placement = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    let _ = unsafe { GetWindowPlacement(hwnd, &mut placement) };
    let command = if placement.showCmd == SW_MAXIMIZE.0 as u32 { SW_RESTORE } else { SW_MAXIMIZE };
    let _ = unsafe { ShowWindow(hwnd, command) };
}

pub(crate) fn start_drag(hwnd: HWND) {
    let mut cursor = POINT::default();
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor) };
    let packed = (cursor.x as u16 as u32) | ((cursor.y as u16 as u32) << 16);
    unsafe {
        let _ = ReleaseCapture();
        let _ = PostMessageW(Some(hwnd), WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(packed as isize));
    }
}

fn low_word(value: usize) -> u32 {
    (value & 0xFFFF) as u32
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_NCCREATE => {
            let create = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
        WM_NCDESTROY => {
            let raw = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut WindowData;
            if !raw.is_null() {
                drop(unsafe { Box::from_raw(raw) });
            }
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
        _ => {}
    }
    let Some(id) = window_id(hwnd) else {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };
    match message {
        WM_DESTROY => {
            taskbar::release(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            runtime::emit(Event::WindowCloseRequested(id));
            LRESULT(0)
        }
        WM_SIZE => {
            if !unsafe { IsIconic(hwnd) }.as_bool() {
                let (width, height) = client_size(hwnd);
                runtime::emit(Event::WindowResized { window: id, width, height });
            }
            LRESULT(0)
        }
        WM_MOVE => {
            runtime::schedule(move |app| app.window_moved(id));
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let focused = low_word(wparam.0) != WA_INACTIVE;
            runtime::emit(Event::WindowFocusChanged { window: id, focused });
            LRESULT(0)
        }
        WM_SETFOCUS => {
            runtime::schedule(move |app| app.restore_focus(id));
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            if let Some(data) = data(hwnd) {
                let scale = scale_of(hwnd);
                let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                info.ptMinTrackSize.x = to_pixels(data.min_size.0, scale);
                info.ptMinTrackSize.y = to_pixels(data.min_size.1, scale);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
            LRESULT(0)
        }
        WM_ERASEBKGND => {
            paint_background(hwnd, HDC(wparam.0 as *mut _), theme_background());
            LRESULT(1)
        }
        WM_SETTINGCHANGE => {
            report_theme();
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        WM_SYSCOMMAND => {
            if menu::system_command(hwnd, wparam.0) {
                LRESULT(0)
            } else {
                unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
            }
        }
        WM_QUERYENDSESSION => {
            runtime::emit(Event::QuitRequested);
            LRESULT(1)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

unsafe extern "system" fn host_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => {
            paint_background(hwnd, HDC(wparam.0 as *mut _), theme_background());
            LRESULT(1)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

unsafe extern "system" fn view_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_ERASEBKGND => {
            paint_background(hwnd, HDC(wparam.0 as *mut _), view_background(hwnd));
            LRESULT(1)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}
