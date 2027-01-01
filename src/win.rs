//! Тонкие обёртки над Win32, общие для всех модулей.
use std::cell::Cell;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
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

/// Прямоугольник — (x, y, ширина, высота)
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

pub fn message_box(text: &str, title: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), flags | MB_SETFOREGROUND) }
}

/// Значение из HKEY_CURRENT_USER как есть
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
