//! Thin wrappers over Win32 shared by all modules.
use std::cell::Cell;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, POINT, RECT, TRUE};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static MAIN: Cell<HWND> = Cell::new(HWND::default());
}

pub fn main_window() -> HWND {
    MAIN.get()
}

pub fn set_main_window(hwnd: HWND) {
    MAIN.set(hwnd);
}

pub fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).unwrap().into() }
}

pub fn register_class(name: PCWSTR, proc: WNDPROC) {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: proc,
            hInstance: instance(),
            lpszClassName: name,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(instance(), PCWSTR(1 as _)).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&class);
    }
}

/// The rectangle is (x, y, width, height). An ordinary window owned by `main_window()`
/// does not appear on the taskbar
pub fn create_window(
    ex_style: WINDOW_EX_STYLE,
    class: PCWSTR,
    text: &str,
    style: WINDOW_STYLE,
    (x, y, w, h): (i32, i32, i32, i32),
    parent: Option<HWND>,
    id: usize,
) -> HWND {
    unsafe {
        CreateWindowExW(
            ex_style,
            class,
            &HSTRING::from(text),
            style,
            x,
            y,
            w,
            h,
            parent.unwrap_or_default(),
            HMENU(id as _),
            instance(),
            None,
        )
        .expect("CreateWindowEx")
    }
}

/// The monitor under the pointer: its work area and scale (1.0 is 100%)
pub fn monitor_at(point: POINT) -> (RECT, f32) {
    let (info, scale) = monitor_info(point);
    (info.rcWork, scale)
}

/// The same, but the whole screen with the taskbar
pub fn screen_at(point: POINT) -> (RECT, f32) {
    let (info, scale) = monitor_info(point);
    (info.rcMonitor, scale)
}

fn monitor_info(point: POINT) -> (MONITORINFO, f32) {
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        (info, dpi as f32 / 96.0)
    }
}

pub fn cursor() -> POINT {
    let mut point = POINT::default();
    let _ = unsafe { GetCursorPos(&mut point) };
    point
}

/// Place for a window with a title bar in the middle of the monitor under the pointer.
/// `w` and `h` are the size of the contents at 100% scale
pub fn place_on_screen(w: f32, h: f32, style: WINDOW_STYLE) -> ((i32, i32, i32, i32), f32) {
    let (area, scale) = monitor_at(cursor());
    let mut frame =
        RECT { right: (w * scale).round() as i32, bottom: (h * scale).round() as i32, ..Default::default() };
    let dpi = (scale * 96.0) as u32;
    let _ = unsafe { AdjustWindowRectExForDpi(&mut frame, style, false, WINDOW_EX_STYLE(0), dpi) };
    let (w, h) = (frame.right - frame.left, frame.bottom - frame.top);
    let x = area.left + (area.right - area.left - w) / 2;
    let y = area.top + (area.bottom - area.top - h) / 2;
    ((x, y, w, h), scale)
}

pub fn use_dark_title(hwnd: HWND, dark: bool) {
    let dark = BOOL::from(dark);
    let value = &dark as *const BOOL as *const std::ffi::c_void;
    let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, value, 4) };
}

pub fn message_box(text: &str, title: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), flags | MB_SETFOREGROUND) }
}

/// A value from HKEY_CURRENT_USER as it is
pub fn registry_bytes(path: PCWSTR, name: PCWSTR) -> Option<Vec<u8>> {
    unsafe {
        let mut size = 0;
        let read = |data, size: &mut u32| {
            RegGetValueW(HKEY_CURRENT_USER, path, name, RRF_RT_ANY, None, data, Some(size)).is_ok()
        };
        if !read(None, &mut size) {
            return None;
        }
        let mut bytes = vec![0u8; size as usize];
        read(Some(bytes.as_mut_ptr() as _), &mut size).then_some(bytes)
    }
}

// ---- Windows of other programs ----

/// All top-level windows, top ones first
pub fn top_windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        (*(list.0 as *mut Vec<HWND>)).push(hwnd);
        TRUE
    }
    let mut list: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut list as *mut _ as isize)) };
    list
}

/// An ordinary program window, not a tooltip, a menu or a service one
pub fn is_program_window(hwnd: HWND) -> bool {
    unsafe {
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        IsWindowVisible(hwnd).as_bool()
            && GetWindow(hwnd, GW_OWNER).is_err()
            && ex_style & WS_EX_TOOLWINDOW.0 == 0
            && GetWindowTextLengthW(hwnd) > 0
    }
}

pub fn process_of(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}
