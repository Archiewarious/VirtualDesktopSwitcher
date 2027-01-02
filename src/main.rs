//! Переключение виртуальных рабочих столов Windows по горячим клавишам,
//! с оверлеем и переносом окон. Настройка — из значка в трее.
//!
//! Хоткеи по умолчанию:
//!   Alt+1..9        — перейти на стол 1..9
//!   Ctrl+Alt+1..9   — перенести активное окно на стол 1..9 (без перехода)
//!   Ctrl+Alt+<тек.> — вернуть последнее перенесённое окно на текущий стол
//!   Shift+Alt+1..9  — перенести окно на стол 1..9 и перейти вместе с ним
#![windows_subsystem = "windows"]

mod autostart;
mod config;
mod desktops;
mod hotkeys;
mod install;
mod menu;
mod overlay;
mod overview;
mod paint;
mod places;
mod rename;
mod reorder;
mod rules;
mod settings;
mod tray;
mod wheel;
mod win;

use hotkeys::Action;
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

// Отладочная сборка живёт отдельно и не мешает установленной программе
#[cfg(not(debug_assertions))]
pub const MAIN_CLASS: PCWSTR = w!("VirtualDesktopSwitcherMain");
#[cfg(debug_assertions)]
pub const MAIN_CLASS: PCWSTR = w!("VirtualDesktopSwitcherDebug");
pub const TASK_NAME: &str =
    if cfg!(debug_assertions) { "VirtualDesktopSwitcher (debug)" } else { "VirtualDesktopSwitcher" };

/// Запуск Планировщиком при входе в Windows
pub const AUTOSTART_ARG: &str = "/autostart";
/// Первый запуск после установки
pub const WELCOME_ARG: &str = "/welcome";
/// Ярлык «Обзор столов»: его можно закрепить на панели задач
pub const OVERVIEW_ARG: &str = "/overview";

/// Таймеры главного окна
pub const TIMER_FOCUS: usize = 1;
pub const TIMER_OVERLAY: usize = 2;
const TIMER_CONNECT: usize = 3;
pub const TIMER_RULES: usize = 4;
pub const TIMER_PLACES: usize = 5;

/// Сообщения главного окна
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
    // Отладочная сборка работает с места, релизная при запуске не из LocalAppData ставит себя туда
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
        // клавиши отзываются сразу, даже когда процессор занят на 100%
        let _ = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
        win::register_class(MAIN_CLASS, Some(main_proc));
        let hwnd =
            win::create_window(WINDOW_EX_STYLE(0), MAIN_CLASS, APP_NAME, WS_POPUP, (0, 0, 0, 0), None, 0);
        win::set_main_window(hwnd);

        // сначала клавиши, всё остальное — после
        hotkeys::apply();
        init_com();
        connect();
        desktops::start_watching();
        rules::start(arg == AUTOSTART_ARG);
        wheel::apply();
        overlay::warm_up();
        if arg == WELCOME_ARG {
            tray::notify("Программа работает. Alt + 1…9 — столы, настройки — по щелчку на значке.", NIIF_INFO);
        }

        if arg == OVERVIEW_ARG {
            desktops::run(Action::Overview);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if settings::is_dialog_message(&msg) || rename::is_dialog_message(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

const FIRST_RETRY_MS: u32 = 250;
thread_local!(static RETRY_MS: Cell<u32> = const { Cell::new(FIRST_RETRY_MS) });

/// Значок в трее и связь с Explorer. При входе в Windows программа запускается раньше
/// панели задач, поэтому повторяет попытку, пока та не появится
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

/// Снять хоткеи и значок, затем выйти из цикла сообщений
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
            // ответить сразу: пока ждёт чужая программа, Windows не даёт спрашивать о столах
            let _ = ReplyMessage(LRESULT(1));
            desktops::run(Action::Overview);
        }
        WM_SETTINGCHANGE => {
            // возможно, сменилась тёмная или светлая тема
            tray::refresh_icon();
            settings::refresh();
        }
        WM_QUERYENDSESSION => {
            places::freeze(true);
            return LRESULT(1);
        }
        // 0 — выключение отменили
        WM_ENDSESSION => places::freeze(wp.0 != 0),
        WM_CLOSE => quit(),
        _ if msg == tray::taskbar_created_message() => connect(),
        _ if msg == rules::shell_message() => rules::on_shell_event(wp.0, HWND(lp.0 as _)),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}
