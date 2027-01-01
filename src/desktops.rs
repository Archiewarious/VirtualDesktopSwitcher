//! Переключение столов, перенос окон и возврат фокуса.
use crate::hotkeys::Action;
use crate::win::main_window;
use crate::{config, overlay, tray, TIMER_FOCUS, WM_DESKTOPS_CHANGED};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, TRUE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::*;

const MAX_DESKTOPS: u32 = 9;
const FOCUS_RETRY_MS: u32 = 10; // стол или окно ещё не готовы — пробуем снова
const FOCUS_ATTEMPTS: u32 = 50;
const FOCUS_CHECK_MS: u32 = 50; // не перехватил ли фокус сам Explorer

/// Окно, которому надо вернуть фокус, когда стол реально переключится
#[derive(Clone, Copy)]
struct PendingFocus {
    hwnd: HWND,
    desktop: u32,
    attempts: u32,
}

thread_local! {
    /// текущий и предыдущий стол
    static CURRENT: Cell<Option<u32>> = const { Cell::new(None) };
    static PREVIOUS: Cell<Option<u32>> = const { Cell::new(None) };
    /// стол -> последнее активное окно на нём
    static LAST_ACTIVE: RefCell<HashMap<u32, HWND>> = RefCell::new(HashMap::new());
    /// последнее перенесённое окно (для «вернуть»)
    static LAST_MOVED: Cell<Option<HWND>> = const { Cell::new(None) };
    /// новое переключение затирает прежнюю запись, так устаревший возврат фокуса отменяется
    static PENDING: Cell<Option<PendingFocus>> = const { Cell::new(None) };
}

// ---- Состояние столов ----

fn current() -> Option<u32> {
    winvd::get_current_desktop().ok()?.get_index().ok()
}

pub fn count() -> u32 {
    winvd::get_desktop_count().unwrap_or(0)
}

/// Имя, которое человек дал столу; у безымянных столов его нет
pub fn name(n: u32) -> Option<String> {
    winvd::get_desktop(n).get_name().ok().filter(|name| !name.is_empty())
}

/// Последний известный текущий стол
pub fn known_current() -> Option<u32> {
    CURRENT.get()
}

fn desktop_of(hwnd: HWND) -> Option<u32> {
    winvd::get_desktop_by_window(hwnd).ok()?.get_index().ok()
}

/// Есть ли стол `n`. Если включено «создавать недостающие», создаёт его
fn ensure_desktop(n: u32) -> bool {
    let mut count = count();
    if count > 0 && config::get().create_missing {
        while count <= n && count < MAX_DESKTOPS && winvd::create_desktop().is_ok() {
            count += 1;
        }
    }
    n < count
}

/// Следит за столами через реестр: Explorer пишет туда каждое переключение, создание и
/// переименование. Поток всё время спит, опроса нет
pub fn start_watching() {
    let target = main_window().0 as isize;
    std::thread::spawn(move || unsafe {
        let path = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");
        let mut key = HKEY::default();
        while RegOpenKeyExW(HKEY_CURRENT_USER, path, 0, KEY_NOTIFY, &mut key).is_err() {
            std::thread::sleep(Duration::from_secs(5));
        }
        let filter = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
        while RegNotifyChangeKeyValue(key, true, filter, None, false).is_ok() {
            let _ = PostMessageW(HWND(target as *mut c_void), WM_DESKTOPS_CHANGED, WPARAM(0), LPARAM(0));
        }
    });
}

/// Столы изменились: возможно, переключил не мы, а Win+Ctrl+стрелка или панель задач
pub fn sync() {
    if let Some(n) = current() {
        let first = CURRENT.get().is_none();
        if CURRENT.get() != Some(n) {
            remember(n);
            if !first {
                overlay::show(n);
            }
        }
    }
}

fn remember(n: u32) {
    let old = CURRENT.replace(Some(n));
    if old != Some(n) {
        PREVIOUS.set(old);
        tray::refresh_icon();
    }
}

// ---- Окна ----

/// Окно живо и не спрятано. Окна на других столах тоже подходят: для Windows они видимые
fn exists(hwnd: HWND) -> bool {
    unsafe { IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() }
}

/// Окно сейчас не рисуется (например, лежит на другом столе)
fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let out = &mut cloaked as *mut u32 as *mut c_void;
    unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, out, 4).is_ok() && cloaked != 0 }
}

fn active_window() -> Option<HWND> {
    let hwnd = unsafe { GetForegroundWindow() };
    (exists(hwnd) && !is_cloaked(hwnd)).then_some(hwnd)
}

/// Активное окно, если оно на столе `desktop`. Во время незавершённого
/// переключения активным может числиться окно с другого стола, его не трогаем
fn active_window_on(desktop: u32) -> Option<HWND> {
    active_window().filter(|&hwnd| desktop_of(hwnd) == Some(desktop))
}

// ---- Действия ----

pub fn run(action: Action) {
    let Some(cur) = current() else { return };
    remember(cur); // стол могли только что сменить не мы, а весть об этом ещё в пути
    match action {
        Action::Switch(n) => switch_to(cur, n),
        Action::Move(n) if n == cur => recall(cur),
        Action::Move(n) => move_window(cur, n),
        Action::Follow(n) => move_and_follow(cur, n),
        Action::Previous => {
            if let Some(n) = PREVIOUS.get().filter(|&n| n < count()) {
                switch_to(cur, n);
            }
        }
        Action::Left => {
            if cur > 0 {
                switch_to(cur, cur - 1);
            }
        }
        Action::Right => {
            if cur + 1 < count() {
                switch_to(cur, cur + 1);
            }
        }
        Action::Pin => toggle_pin(),
    }
}

fn switch_to(cur: u32, n: u32) {
    if n == cur || !ensure_desktop(n) {
        return;
    }
    if let Some(hwnd) = active_window() {
        LAST_ACTIVE.with_borrow_mut(|map| map.insert(cur, hwnd));
    }
    PENDING.set(None);
    arrive(n);
    if let Some(hwnd) = LAST_ACTIVE.with_borrow(|map| map.get(&n).copied()) {
        focus(hwnd, n);
    }
}

fn arrive(n: u32) {
    if winvd::switch_desktop(n).is_ok() {
        overlay::show(n);
        remember(n);
    }
}

/// Перенести активное окно на стол `n` и остаться на текущем
fn move_window(cur: u32, n: u32) {
    let Some(hwnd) = active_window_on(cur) else { return };
    if ensure_desktop(n) {
        let _ = winvd::move_window_to_desktop(n, &hwnd);
        LAST_MOVED.set(Some(hwnd));
    }
}

/// «Перенести на текущий стол» = вернуть сюда последнее перенесённое окно
fn recall(cur: u32) {
    if let Some(hwnd) = LAST_MOVED.get().filter(|&hwnd| exists(hwnd)) {
        let _ = winvd::move_window_to_desktop(cur, &hwnd);
        LAST_MOVED.set(None);
        focus(hwnd, cur);
    }
}

/// Перенести активное окно на стол `n` и перейти туда вместе с ним
fn move_and_follow(cur: u32, n: u32) {
    if n == cur {
        return;
    }
    let Some(hwnd) = active_window_on(cur) else { return };
    if !ensure_desktop(n) {
        return;
    }
    let _ = winvd::move_window_to_desktop(n, &hwnd);
    LAST_MOVED.set(Some(hwnd));
    LAST_ACTIVE.with_borrow_mut(|map| map.insert(n, hwnd));
    arrive(n);
    focus(hwnd, n);
}

/// Показывать активное окно на всех столах или снова только на одном
fn toggle_pin() {
    let Some(hwnd) = active_window() else { return };
    let Ok(pinned) = winvd::is_pinned_window(hwnd) else { return };
    let done = if pinned { winvd::unpin_window(hwnd) } else { winvd::pin_window(hwnd) };
    if done.is_ok() {
        overlay::show_message(if pinned { "Окно только на этом столе" } else { "Окно на всех столах" });
    }
}

// ---- Фокус ----

fn focus(hwnd: HWND, desktop: u32) {
    try_focus(PendingFocus { hwnd, desktop, attempts: FOCUS_ATTEMPTS });
}

fn schedule(focus: PendingFocus, ms: u32) {
    PENDING.set(Some(focus));
    unsafe { SetTimer(main_window(), TIMER_FOCUS, ms, None) };
}

pub fn on_focus_timer() {
    let _ = unsafe { KillTimer(main_window(), TIMER_FOCUS) };
    if let Some(focus) = PENDING.take() {
        try_focus(focus);
    }
}

fn try_focus(focus: PendingFocus) {
    let PendingFocus { hwnd, desktop, attempts } = focus;
    if current() != Some(desktop) || is_cloaked(hwnd) {
        if attempts > 0 {
            schedule(PendingFocus { attempts: attempts - 1, ..focus }, FOCUS_RETRY_MS);
        }
        return;
    }
    if !exists(hwnd) {
        // окно закрылось — забываем его
        LAST_ACTIVE.with_borrow_mut(|map| map.retain(|_, known| *known != hwnd));
        return;
    }
    // окно уехало на другой стол — не тянуть его фокусом обратно
    if desktop_of(hwnd) != Some(desktop) {
        return;
    }
    if unsafe { GetForegroundWindow() } != hwnd {
        activate(hwnd);
    }
    // Explorer после переключения сам активирует верхнее окно и может опередить нас;
    // одна проверка чуть позже это исправит
    if attempts > 0 {
        schedule(PendingFocus { attempts: 0, ..focus }, FOCUS_CHECK_MS);
    }
}

fn activate(hwnd: HWND) {
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_invalid() {
            let _ = SetForegroundWindow(hwnd);
            return;
        }
        // Windows разрешает менять активное окно тому, кто делит ввод с нынешним активным
        let me = GetCurrentThreadId();
        let other = GetWindowThreadProcessId(foreground, None);
        let _ = AttachThreadInput(me, other, TRUE);
        let _ = SetForegroundWindow(hwnd);
        let _ = BringWindowToTop(hwnd);
        let _ = AttachThreadInput(me, other, false);
    }
}
