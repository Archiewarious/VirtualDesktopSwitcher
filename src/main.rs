//! Switches Windows virtual desktops with hotkeys, moves windows between them and shows
//! the desktop number on screen. The settings open from the tray icon.
//!
//! Default hotkeys:
//!   Alt+1..9            — go to desktop 1..9
//!   Ctrl+Alt+1..9       — send the active window to desktop 1..9 and stay
//!   Ctrl+Alt+<current>  — bring back the window sent away last
//!   Shift+Alt+1..9      — take the active window to desktop 1..9 and go with it
//!   Win+Alt             — overview of all desktops
#![windows_subsystem = "windows"]

mod autostart;
mod config;
mod desktops;
mod field;
mod hotkeys;
mod install;
mod lang;
mod menu;
mod overlay;
mod overview;
mod paint;
mod places;
mod rename;
mod reorder;
mod rules;
mod session;
mod settings;
mod tray;
mod wheel;
mod win;

use hotkeys::Action;
use lang::tr;
use std::cell::Cell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{
    GetCurrentProcess, SetPriorityClass, ABOVE_NORMAL_PRIORITY_CLASS,
};
use windows::Win32::UI::Shell::NIIF_INFO;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const APP_NAME: &str = "Virtual Desktop Switcher";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// The debug build lives separately and does not disturb the installed program
#[cfg(not(debug_assertions))]
pub const MAIN_CLASS: PCWSTR = w!("VirtualDesktopSwitcherMain");
#[cfg(debug_assertions)]
pub const MAIN_CLASS: PCWSTR = w!("VirtualDesktopSwitcherDebug");
pub const TASK_NAME: &str =
    if cfg!(debug_assertions) { "VirtualDesktopSwitcher (debug)" } else { "VirtualDesktopSwitcher" };

/// Started by Task Scheduler at sign-in
pub const AUTOSTART_ARG: &str = "/autostart";
/// First start after installation
pub const WELCOME_ARG: &str = "/welcome";
/// The “Desktop overview” shortcut, it can be pinned to the taskbar
pub const OVERVIEW_ARG: &str = "/overview";

/// Timers of the main window
pub const TIMER_FOCUS: usize = 1;
pub const TIMER_OVERLAY: usize = 2;
const TIMER_CONNECT: usize = 3;
pub const TIMER_RULES: usize = 4;
pub const TIMER_PLACES: usize = 5;
pub const TIMER_SESSION: usize = 6;

/// Messages of the main window
pub const WM_TRAY: u32 = WM_APP;
pub const WM_HOOK_HOTKEY: u32 = WM_APP + 1;
pub const WM_DESKTOPS_CHANGED: u32 = WM_APP + 2;
pub const WM_SHOW_SETTINGS: u32 = WM_APP + 3;
pub const WM_WHEEL: u32 = WM_APP + 4;
pub const WM_SHOW_OVERVIEW: u32 = WM_APP + 5;

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    if arg == "/uninstall" {
        init_com();
        install::close_running_copy();
        install::uninstall();
        return;
    }
    // The debug build works in place, the release one installs itself when started outside LocalAppData
    if !cfg!(debug_assertions) && !install::is_installed_copy() {
        init_com();
        install::close_running_copy();
        install::install();
        return;
    }
    if let Some(running) = install::running_copy() {
        let message = if arg == OVERVIEW_ARG { WM_SHOW_OVERVIEW } else { WM_SHOW_SETTINGS };
        if arg == AUTOSTART_ARG || install::ask(running, message) {
            return;
        }
        install::close_running_copy();
    }
    run(&arg);
}

fn init_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

fn run(arg: &str) {
    unsafe {
        // hotkeys respond at once even when the processor is fully busy
        let _ = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
        win::register_class(MAIN_CLASS, Some(main_proc));
        let hwnd =
            win::create_window(WINDOW_EX_STYLE(0), MAIN_CLASS, APP_NAME, WS_POPUP, (0, 0, 0, 0), None, 0);
        win::set_main_window(hwnd);

        // hotkeys first, everything else after them
        hotkeys::apply();
        init_com();
        connect();
        desktops::start_watching();
        rules::start(arg == AUTOSTART_ARG);
        session::start(arg == AUTOSTART_ARG);
        wheel::apply();
        overlay::warm_up();
        if arg == WELCOME_ARG {
            let text = tr("The program is running. Alt + 1…9 switches desktops, Win + Alt shows all of them. Click the icon for settings.");
            tray::notify(text, NIIF_INFO);
        }

        if arg == OVERVIEW_ARG {
            desktops::run(Action::Overview);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if settings::is_dialog_message(&msg)
                || rename::is_dialog_message(&msg)
                || overview::is_dialog_message(&msg)
            {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

const FIRST_RETRY_MS: u32 = 250;
thread_local!(static RETRY_MS: Cell<u32> = const { Cell::new(FIRST_RETRY_MS) });

/// Tray icon and the connection to Explorer. At sign-in the program starts before the taskbar,
/// so it keeps trying until the taskbar appears
fn connect() {
    desktops::sync();
    let ready = tray::refresh_icon() && desktops::known_current().is_some();
    unsafe {
        if ready {
            let _ = KillTimer(win::main_window(), TIMER_CONNECT);
            RETRY_MS.set(FIRST_RETRY_MS);
        } else {
            SetTimer(win::main_window(), TIMER_CONNECT, RETRY_MS.get(), None);
            RETRY_MS.set((RETRY_MS.get() * 5 / 4).min(30_000));
        }
    }
}

/// Remove the hotkeys and the icon, then leave the message loop
pub fn quit() {
    hotkeys::clear();
    tray::remove_icon();
    unsafe { PostQuitMessage(0) };
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY | WM_HOOK_HOTKEY => {
            if let Some(action) = hotkeys::action(wp.0) {
                desktops::run(action);
            }
        }
        WM_TIMER => match wp.0 {
            TIMER_FOCUS => desktops::on_focus_timer(),
            TIMER_OVERLAY => overlay::on_timer(),
            TIMER_CONNECT => connect(),
            TIMER_RULES => rules::on_timer(),
            TIMER_PLACES => places::on_timer(),
            TIMER_SESSION => session::on_timer(),
            _ => {}
        },
        WM_DESKTOPS_CHANGED => {
            desktops::sync();
            places::schedule();
        }
        WM_WHEEL => wheel::on_wheel(lp.0 as i32),
        WM_TRAY => tray::on_event(lp.0 as u32),
        WM_SHOW_SETTINGS => {
            settings::show_window();
            return LRESULT(1);
        }
        WM_SHOW_OVERVIEW => {
            // answer at once: while another program waits, Windows does not let us ask about desktops
            let _ = ReplyMessage(LRESULT(1));
            desktops::run(Action::Overview);
        }
        WM_SETTINGCHANGE => {
            // the theme may have changed to dark or light
            tray::refresh_icon();
            settings::refresh();
        }
        WM_QUERYENDSESSION => {
            places::freeze(true);
            return LRESULT(1);
        }
        // 0 — the shutdown was cancelled
        WM_ENDSESSION => places::freeze(wp.0 != 0),
        WM_CLOSE => quit(),
        _ if msg == tray::taskbar_created_message() => connect(),
        _ if msg == rules::shell_message() => rules::on_shell_event(wp.0, HWND(lp.0 as _)),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}
