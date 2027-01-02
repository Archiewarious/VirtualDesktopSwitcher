//! Tray icon with the number of the current desktop, its menu and notifications.
use crate::lang::{fill, tr};
use crate::menu::{self, Entry};
use crate::paint::{rect, Canvas, Font};
use crate::win::{cursor, instance, main_window, message_box, registry_bytes};
use crate::{config, desktops, hotkeys, install, quit, session, settings};
use crate::{hotkeys::Action, APP_NAME, VERSION, WM_TRAY};
use std::cell::Cell;
use windows::core::{w, PCWSTR};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ICON_APP: usize = 1;
const ICON_PAUSED: usize = 2;

thread_local! {
    /// the icon drawn with a number: it must be freed after it is replaced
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

/// Explorer sends this message when the taskbar has been created again
pub fn taskbar_created_message() -> u32 {
    thread_local!(static MSG: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    MSG.with(|msg| *msg)
}

/// Add the icon or update the existing one. false — there is no taskbar yet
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
        _ if hotkeys::is_paused() => tr("paused").to_string(),
        Some(n) => fill("desktop {}", &[&(n + 1)]),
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

/// A plate with a digit: white on a dark taskbar, dark on a light one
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

    // the opacity comes from the shape of the plate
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

// ---- Menu ----

const CMD_SETTINGS: usize = 1;
const CMD_PAUSE: usize = 2;
const CMD_UNINSTALL: usize = 3;
const CMD_EXIT: usize = 4;
const CMD_REOPEN: usize = 5;
/// CMD_ACTION + number in ACTIONS
const CMD_ACTION: usize = 50;
const ACTIONS: [Action; 6] = [
    Action::Create,
    Action::Rename,
    Action::ShiftLeft,
    Action::ShiftRight,
    Action::Remove,
    Action::Overview,
];
/// CMD_DESKTOP + number of the desktop
const CMD_DESKTOP: usize = 100;

fn show_menu() {
    let current = desktops::known_current();
    let item = |id: usize, text: &str| Entry::Item(id, text.to_string(), false);
    let mut entries: Vec<Entry> = (0..desktops::count())
        .map(|n| {
            let name = desktops::name(n).map_or(String::new(), |name| format!(" — {name}"));
            Entry::Item(CMD_DESKTOP + n as usize, fill("Desktop {}", &[&(n + 1)]) + &name, current == Some(n))
        })
        .collect();
    if session::is_waiting() {
        entries.extend([Entry::Line, item(CMD_REOPEN, tr("Open what was open before"))]);
    }
    entries.extend([
        Entry::Line,
        item(CMD_ACTION + 5, tr("Desktop overview")),
        item(CMD_ACTION, tr("New desktop")),
        Entry::Sub(
            tr("This desktop"),
            vec![
                item(CMD_ACTION + 1, tr("Rename")),
                item(CMD_ACTION + 2, tr("Move left")),
                item(CMD_ACTION + 3, tr("Move right")),
                item(CMD_ACTION + 4, tr("Remove")),
            ],
        ),
        Entry::Line,
        item(CMD_SETTINGS, tr("Settings")),
        Entry::Item(CMD_PAUSE, tr("Pause").to_string(), hotkeys::is_paused()),
        Entry::Line,
    ]);
    if install::is_installed_copy() {
        entries.push(item(CMD_UNINSTALL, tr("Uninstall…")));
    }
    entries.push(item(CMD_EXIT, tr("Exit")));

    match menu::choose(main_window(), &entries, CMD_SETTINGS, cursor()) {
        CMD_SETTINGS => settings::show_window(),
        CMD_PAUSE => {
            hotkeys::toggle_pause();
            refresh_icon();
        }
        CMD_UNINSTALL => {
            let question = tr("Remove Virtual Desktop Switcher from this computer?");
            if message_box(question, tr("Uninstall"), MB_YESNO | MB_ICONERROR | MB_DEFBUTTON2) == IDYES {
                install::start_self("/uninstall");
            }
        }
        CMD_EXIT => quit(),
        CMD_REOPEN => session::open_all(),
        id if (CMD_ACTION..CMD_DESKTOP).contains(&id) => desktops::run(ACTIONS[id - CMD_ACTION]),
        id if id >= CMD_DESKTOP => desktops::run(Action::Switch((id - CMD_DESKTOP) as u32)),
        _ => {}
    }
}
