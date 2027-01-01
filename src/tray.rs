//! Значок в трее с номером текущего стола, меню и всплывающие уведомления.
use crate::paint::{rect, Canvas, Font, Theme};
use crate::win::{instance, main_window, message_box, registry_bytes};
use crate::{autostart, config, desktops, hotkeys, install, quit, settings};
use crate::{hotkeys::Action, APP_NAME, RESTART_ARG, VERSION, WM_TRAY};
use std::cell::Cell;
use windows::core::{w, HSTRING, PCSTR, PCWSTR};
use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ICON_APP: usize = 1;
const ICON_PAUSED: usize = 2;

thread_local! {
    /// нарисованный значок с номером: его надо освободить после замены
    static NUMBER_ICON: Cell<Option<HICON>> = const { Cell::new(None) };
}

fn copy_text(target: &mut [u16], text: &str) {
    let room = target.len() - 1;
    for (slot, ch) in target[..room].iter_mut().zip(text.encode_utf16()) {
        *slot = ch;
    }
}

fn icon_data(flags: NOTIFY_ICON_DATA_FLAGS) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: main_window(),
        uID: 1,
        uFlags: flags,
        uCallbackMessage: WM_TRAY,
        ..Default::default()
    }
}

/// Explorer рассылает это сообщение, когда панель задач создана заново
pub fn taskbar_created_message() -> u32 {
    thread_local!(static MSG: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    MSG.with(|msg| *msg)
}

/// Добавить значок или обновить существующий. false — панели задач ещё нет
pub fn refresh_icon() -> bool {
    let mut data = icon_data(NIF_MESSAGE | NIF_ICON | NIF_TIP);
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
    let current = desktops::known_current();
    let drawn = match current {
        Some(n) if config::get().tray_number && !hotkeys::is_paused() => number_icon(n + 1, size),
        _ => None,
    };
    data.hIcon = drawn.unwrap_or_else(|| {
        resource_icon(if hotkeys::is_paused() { ICON_PAUSED } else { ICON_APP }, size)
    });
    let state = match current {
        _ if hotkeys::is_paused() => "хоткеи на паузе".to_string(),
        Some(n) => format!("стол {}", n + 1),
        None => format!("v{VERSION}"),
    };
    copy_text(&mut data.szTip, &format!("{APP_NAME} — {state}"));
    unsafe {
        let shown = Shell_NotifyIconW(NIM_MODIFY, &data).as_bool()
            || Shell_NotifyIconW(NIM_ADD, &data).as_bool();
        if let Some(old) = NUMBER_ICON.replace(drawn) {
            let _ = DestroyIcon(old);
        }
        shown
    }
}

fn resource_icon(id: usize, size: i32) -> HICON {
    let icon = unsafe { LoadImageW(instance(), PCWSTR(id as _), IMAGE_ICON, size, size, LR_SHARED) };
    icon.map(|icon| HICON(icon.0)).unwrap_or_default()
}

/// Плашка с цифрой: белая на тёмной панели задач, тёмная на светлой
fn number_icon(number: u32, size: i32) -> Option<HICON> {
    let path = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let light = registry_bytes(path, w!("SystemUsesLightTheme")).is_some_and(|v| v.first() == Some(&1));
    let (plate, digit) = if light { (0x1A1A1A, 0xFFFFFF) } else { (0xFFFFFF, 0x000000) };
    let s = size as f32;
    let full = rect(0.0, 0.0, s, s);

    let mut shape = Canvas::new(size, size);
    shape.fill(0);
    shape.round_rect(full, s * 0.22, 0xFFFFFF);

    let mut image = Canvas::new(size, size);
    image.fill(plate);
    let height = if number < 10 { s * 0.92 } else { s * 0.66 };
    let font = Font::new("Segoe UI", height, 700);
    let area = rect(0.0, -(s * 0.04).round(), s, s);
    image.text(&number.to_string(), area, &font, digit, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP);

    // прозрачность берётся из формы плашки
    for (pixel, mask) in image.pixels().iter_mut().zip(shape.pixels().iter()) {
        *pixel = (mask & 0xFF) << 24 | *pixel & 0xFFFFFF;
    }
    unsafe {
        let mask = CreateBitmap(size, size, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), hbmColor: image.finish(), hbmMask: mask, ..Default::default() };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(mask);
        icon
    }
}

pub fn remove_icon() {
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(NOTIFY_ICON_DATA_FLAGS(0))) };
}

pub fn notify(text: &str, kind: NOTIFY_ICON_INFOTIP_FLAGS) {
    let mut data = icon_data(NIF_INFO);
    data.dwInfoFlags = kind;
    copy_text(&mut data.szInfoTitle, APP_NAME);
    copy_text(&mut data.szInfo, text);
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
}

pub fn on_event(event: u32) {
    match event {
        WM_LBUTTONUP => settings::show_window(),
        WM_RBUTTONUP => show_menu(),
        _ => {}
    }
}

// ---- Меню ----

const CMD_SETTINGS: usize = 1;
const CMD_PAUSE: usize = 2;
const CMD_STARTUP: usize = 3;
const CMD_RESTART: usize = 4;
const CMD_UNINSTALL: usize = 5;
const CMD_EXIT: usize = 6;
/// CMD_DESKTOP + номер стола
const CMD_DESKTOP: usize = 100;

/// Тёмное меню. Официального способа нет, все пользуются функцией №135 из uxtheme;
/// если её не станет, меню просто останется светлым
fn theme_menus() {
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

fn show_menu() {
    theme_menus();
    let autostart = autostart::is_enabled();
    let command = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let add = |id: usize, text: &str, checked: bool| {
            let flags = MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED };
            // & в имени стола — просто символ, а не подчёркивание
            let _ = AppendMenuW(menu, flags, id, &HSTRING::from(text.replace('&', "&&")));
        };
        let separator = || {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        };
        for n in 0..desktops::count() {
            let name = desktops::name(n).unwrap_or_else(|| "Рабочий стол".to_string());
            add(CMD_DESKTOP + n as usize, &format!("{}  {name}", n + 1), desktops::known_current() == Some(n));
        }
        separator();
        add(CMD_SETTINGS, "Настройки...", false);
        add(CMD_PAUSE, "Приостановить хоткеи", hotkeys::is_paused());
        add(CMD_STARTUP, "Запускать при входе в Windows", autostart);
        separator();
        add(CMD_RESTART, "Перезапустить", false);
        if install::is_installed_copy() {
            add(CMD_UNINSTALL, "Удалить программу", false);
        }
        add(CMD_EXIT, "Выход", false);
        let _ = SetMenuDefaultItem(menu, CMD_SETTINGS as u32, 0);

        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        // без активного окна меню не закроется щелчком мимо него
        let _ = SetForegroundWindow(main_window());
        let flags = TPM_RETURNCMD | TPM_NONOTIFY;
        let command = TrackPopupMenuEx(menu, flags.0, cursor.x, cursor.y, main_window(), None);
        let _ = PostMessageW(main_window(), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        command.0 as usize
    };
    match command {
        CMD_SETTINGS => settings::show_window(),
        CMD_PAUSE => {
            hotkeys::toggle_pause();
            refresh_icon();
        }
        CMD_STARTUP => install::set_autostart(!autostart),
        CMD_RESTART => {
            quit();
            install::start_self(RESTART_ARG);
        }
        CMD_UNINSTALL => {
            let question = "Удалить Virtual Desktop Switcher с компьютера?";
            if message_box(question, "Удаление", MB_YESNO | MB_ICONERROR | MB_DEFBUTTON2) == IDYES {
                install::start_self("/uninstall");
            }
        }
        CMD_EXIT => quit(),
        id if id >= CMD_DESKTOP => desktops::run(Action::Switch((id - CMD_DESKTOP) as u32)),
        _ => {}
    }
}
