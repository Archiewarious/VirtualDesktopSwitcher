//! Всплывающие меню: в трее и в окне настроек.
use crate::paint::Theme;
use windows::core::{w, HSTRING, PCSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum Entry {
    /// номер команды (не ноль), текст, галочка
    Item(usize, String, bool),
    Sub(&'static str, Vec<Entry>),
    Line,
}

/// Тёмное меню. Официального способа нет, все пользуются функцией №135 из uxtheme;
/// если её не станет, меню просто останется светлым
fn apply_theme() {
    unsafe {
        let Ok(module) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        if let Some(set_mode) = GetProcAddress(module, PCSTR(135 as _)) {
            let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            set_mode(if Theme::current().dark { 2 } else { 3 });
        }
        if let Some(flush) = GetProcAddress(module, PCSTR(136 as _)) {
            let flush: extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

unsafe fn build(entries: &[Entry]) -> windows::core::Result<HMENU> {
    let menu = CreatePopupMenu()?;
    // & в названии — просто символ, а не подчёркивание
    let plain = |text: &str| HSTRING::from(text.replace('&', "&&"));
    for entry in entries {
        match entry {
            Entry::Item(id, text, checked) => {
                let flags = MF_STRING | if *checked { MF_CHECKED } else { MF_UNCHECKED };
                AppendMenuW(menu, flags, *id, &plain(text))?;
            }
            Entry::Sub(text, entries) => {
                AppendMenuW(menu, MF_POPUP, build(entries)?.0 as usize, &plain(text))?;
            }
            Entry::Line => AppendMenuW(menu, MF_SEPARATOR, 0, None)?,
        }
    }
    Ok(menu)
}

/// Показать меню и дождаться выбора. 0 — ничего не выбрано
pub fn choose(owner: HWND, entries: &[Entry], default: usize, at: POINT) -> usize {
    apply_theme();
    unsafe {
        let Ok(menu) = build(entries) else { return 0 };
        if default != 0 {
            let _ = SetMenuDefaultItem(menu, default as u32, 0);
        }
        // без активного окна меню не закроется щелчком мимо него
        let _ = SetForegroundWindow(owner);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY;
        let command = TrackPopupMenuEx(menu, flags.0, at.x, at.y, owner, None);
        let _ = PostMessageW(owner, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        command.0 as usize
    }
}
