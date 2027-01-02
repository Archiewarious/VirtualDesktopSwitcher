//! Переключение столов, перенос окон и возврат фокуса.
use crate::hotkeys::Action;
use crate::win::main_window;
use crate::{config, overlay, overview, rename, reorder, rules, tray, TIMER_FOCUS, WM_DESKTOPS_CHANGED};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::time::Duration;
use windows::core::{w, GUID};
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
    /// текущий стол: номер и постоянный id (номера меняются, когда столы двигают и удаляют)
    static CURRENT: Cell<Option<(u32, GUID)>> = const { Cell::new(None) };
    static PREVIOUS: Cell<Option<GUID>> = const { Cell::new(None) };
    /// стол -> последнее активное окно на нём
    static LAST_ACTIVE: RefCell<HashMap<GUID, HWND>> = RefCell::new(HashMap::new());
    /// последнее перенесённое окно (для «вернуть»)
    static LAST_MOVED: Cell<Option<HWND>> = const { Cell::new(None) };
    /// новое переключение затирает прежнюю запись, так устаревший возврат фокуса отменяется
    static PENDING: Cell<Option<PendingFocus>> = const { Cell::new(None) };
}

// ---- Состояние столов ----

fn current() -> Option<(u32, GUID)> {
    let desktop = winvd::get_current_desktop().ok()?;
    Some((desktop.get_index().ok()?, desktop.get_id().ok()?))
}

fn current_number() -> Option<u32> {
    current().map(|(n, _)| n)
}

fn id_of(n: u32) -> Option<GUID> {
    winvd::get_desktop(n).get_id().ok()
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
    CURRENT.get().map(|(n, _)| n)
}

pub fn desktop_of(hwnd: HWND) -> Option<u32> {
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
    if let Some((n, id)) = current() {
        let old = CURRENT.get();
        remember(n, id);
        if old.is_some_and(|(_, old)| old != id) {
            overview::close();
            overlay::show(n);
        }
    }
}

fn remember(n: u32, id: GUID) {
    let old = CURRENT.replace(Some((n, id)));
    if old != Some((n, id)) {
        if let Some((_, old)) = old.filter(|(_, old)| *old != id) {
            PREVIOUS.set(Some(old));
        }
        tray::refresh_icon();
    }
}

// ---- Окна ----

/// Окно живо и не спрятано. Окна на других столах тоже подходят: для Windows они видимые
fn exists(hwnd: HWND) -> bool {
    unsafe { IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() }
}

/// Окно сейчас не рисуется (например, лежит на другом столе)
pub fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let out = &mut cloaked as *mut u32 as *mut c_void;
    unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, out, 4).is_ok() && cloaked != 0 }
}

fn active_window() -> Option<HWND> {
    let hwnd = unsafe { GetForegroundWindow() };
    (exists(hwnd) && !is_cloaked(hwnd) && !overview::is_overview(hwnd)).then_some(hwnd)
}

/// Закреплено на всех столах само окно или вся его программа
pub fn is_pinned(hwnd: HWND) -> bool {
    winvd::is_pinned_window(hwnd).unwrap_or(false) || winvd::is_pinned_app(hwnd).unwrap_or(false)
}

/// Активное окно, если оно на столе `desktop`. Во время незавершённого
/// переключения активным может числиться окно с другого стола, его не трогаем
fn active_window_on(desktop: u32) -> Option<HWND> {
    active_window().filter(|&hwnd| desktop_of(hwnd) == Some(desktop))
}

// ---- Действия ----

pub fn run(action: Action) {
    let Some((cur, id)) = current() else { return };
    remember(cur, id); // стол могли только что сменить не мы, а весть об этом ещё в пути
    match action {
        Action::Switch(n) => switch_to(cur, n),
        Action::Move(n) if n == cur => recall(cur),
        Action::Move(n) => move_window(cur, n),
        Action::Follow(n) => move_and_follow(cur, n),
        Action::Overview => overview::toggle(cur),
        Action::Previous => {
            let previous = PREVIOUS.get().and_then(|id| winvd::get_desktop(id).get_index().ok());
            if let Some(n) = previous {
                switch_to(cur, n);
            }
        }
        Action::Left | Action::Right => {
            if let Some(n) = neighbour(cur, action == Action::Right, config::get().wrap) {
                switch_to(cur, n);
            }
        }
        Action::WindowLeft | Action::WindowRight => {
            if let Some(n) = neighbour(cur, action == Action::WindowRight, config::get().wrap) {
                move_and_follow(cur, n);
            }
        }
        Action::Pin => toggle_pin(),
        Action::PinApp => toggle_pin_app(),
        Action::OnTop => toggle_on_top(),
        Action::Create => {
            if let Some(n) = winvd::create_desktop().ok().and_then(|desktop| desktop.get_index().ok()) {
                switch_to(cur, n);
            }
        }
        Action::Remove => remove(cur, id),
        Action::Rename => rename::show(cur, id),
        Action::ShiftLeft | Action::ShiftRight => {
            let target = neighbour(cur, action == Action::ShiftRight, false);
            if let Some(n) = target.filter(|&n| reorder::move_desktop(id, n)) {
                rules::renumber(|desktop| match desktop {
                    _ if desktop == cur => n,
                    _ if desktop == n => cur,
                    _ => desktop,
                });
                remember(n, id);
                overlay::show(n);
            }
        }
    }
}

fn neighbour(cur: u32, right: bool, wrap: bool) -> Option<u32> {
    step(cur, count(), right, wrap)
}

fn step(cur: u32, count: u32, right: bool, wrap: bool) -> Option<u32> {
    match right {
        true if cur + 1 < count => Some(cur + 1),
        true => (wrap && count > 1).then_some(0),
        false if cur > 0 => Some(cur - 1),
        false => (wrap && count > 1).then(|| count - 1),
    }
}

fn switch_to(cur: u32, n: u32) {
    if n == cur || !ensure_desktop(n) {
        return;
    }
    save_active_window();
    PENDING.set(None);
    arrive(n);
    focus_last(n);
}

/// Запомнить, с каким окном работали на текущем столе
pub fn save_active_window() {
    if let (Some(hwnd), Some((_, id))) = (active_window(), CURRENT.get()) {
        LAST_ACTIVE.with_borrow_mut(|map| map.insert(id, hwnd));
    }
}

pub fn restore_active_window() {
    if let Some(n) = known_current() {
        focus_last(n);
    }
}

// ---- Для обзора ----

pub fn go_to(n: u32) {
    match known_current() {
        Some(cur) if cur != n => switch_to(cur, n),
        _ => restore_active_window(),
    }
}

pub fn go_to_window(hwnd: HWND, n: u32) {
    PENDING.set(None);
    if let Some(id) = id_of(n) {
        LAST_ACTIVE.with_borrow_mut(|map| map.insert(id, hwnd));
    }
    if known_current() != Some(n) {
        arrive(n);
    }
    if unsafe { IsIconic(hwnd) }.as_bool() {
        let _ = unsafe { ShowWindowAsync(hwnd, SW_RESTORE) };
    }
    focus(hwnd, n);
}

/// Перенести любое окно; `n` сразу за последним столом — на новый стол
pub fn move_to(hwnd: HWND, n: u32) -> bool {
    let moved =
        (n < count() || winvd::create_desktop().is_ok()) && winvd::move_window_to_desktop(n, &hwnd).is_ok();
    if moved {
        rules::settle(hwnd, n);
    }
    moved
}

/// Вернуть фокус окну, с которым работали на этом столе
fn focus_last(n: u32) {
    let last = id_of(n).and_then(|id| LAST_ACTIVE.with_borrow(|map| map.get(&id).copied()));
    if let Some(hwnd) = last {
        focus(hwnd, n);
    }
}

/// Удалить текущий стол; его окна окажутся на соседнем
fn remove(cur: u32, id: GUID) {
    let Some(n) = neighbour(cur, cur == 0, false) else {
        overlay::show_message("Это единственный стол");
        return;
    };
    let Some(target) = id_of(n) else { return };
    PENDING.set(None);
    arrive(n);
    if destroy(cur, id, n, target) {
        if let Some(n) = known_current() {
            overlay::show(n);
            focus_last(n);
        }
    }
}

/// Удалить любой стол из обзора. Если он текущий, мы окажемся на соседнем
pub fn remove_at(n: u32) -> bool {
    let Some(next) = neighbour(n, n == 0, false) else { return false };
    let (Some(id), Some(target)) = (id_of(n), id_of(next)) else { return false };
    if current_number() == Some(n) {
        PENDING.set(None);
        if winvd::switch_desktop(next).is_err() {
            return false;
        }
        remember(next, target);
    }
    destroy(n, id, next, target)
}

/// Удалить стол `n`, его окна отправить на `next`
fn destroy(n: u32, id: GUID, next: u32, target: GUID) -> bool {
    if winvd::remove_desktop(id, target).is_err() {
        return false;
    }
    PREVIOUS.set(None);
    LAST_ACTIVE.with_borrow_mut(|map| map.remove(&id));
    rules::renumber(|desktop| after_removal(desktop, n, next));
    if let Some((n, id)) = current() {
        remember(n, id);
    }
    true
}

/// Новый номер стола `desktop`, когда стол `n` удалили, а его окна ушли на `next`
fn after_removal(desktop: u32, n: u32, next: u32) -> u32 {
    let desktop = if desktop == n { next } else { desktop };
    desktop - (desktop > n) as u32
}

fn arrive(n: u32) {
    if winvd::switch_desktop(n).is_ok() {
        overview::close(); // остался на прежнем столе
        overlay::show(n);
        if let Some(id) = id_of(n) {
            remember(n, id);
        }
    }
}

/// Перенести активное окно на стол `n` и остаться на текущем
fn move_window(cur: u32, n: u32) {
    let Some(hwnd) = active_window_on(cur) else { return };
    if ensure_desktop(n) {
        let _ = winvd::move_window_to_desktop(n, &hwnd);
        LAST_MOVED.set(Some(hwnd));
        rules::settle(hwnd, n);
    }
}

/// «Перенести на текущий стол» = вернуть сюда последнее перенесённое окно
fn recall(cur: u32) {
    if let Some(hwnd) = LAST_MOVED.get().filter(|&hwnd| exists(hwnd)) {
        let _ = winvd::move_window_to_desktop(cur, &hwnd);
        LAST_MOVED.set(None);
        focus(hwnd, cur);
        rules::settle(hwnd, cur);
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
    if let Some(id) = id_of(n) {
        LAST_ACTIVE.with_borrow_mut(|map| map.insert(id, hwnd));
    }
    arrive(n);
    focus(hwnd, n);
    rules::settle(hwnd, n);
}

/// Отправить только что открытое окно на его стол. Ok(false) — оно уже там или стола нет,
/// Err — Windows ещё не знает это окно
pub fn send_new_window(hwnd: HWND, n: u32) -> Result<bool, ()> {
    let now = desktop_of(hwnd).ok_or(())?;
    if now == n || !ensure_desktop(n) {
        return Ok(false);
    }
    winvd::move_window_to_desktop(n, &hwnd).map_err(|_| ())?;
    if let Some(id) = id_of(n) {
        LAST_ACTIVE.with_borrow_mut(|map| map.insert(id, hwnd));
    }
    Ok(true)
}

pub const REFUSED: &str = "Windows не даёт управлять этим окном";

/// Показывать активное окно на всех столах или снова только на одном
fn toggle_pin() {
    let Some(hwnd) = active_window() else { return };
    let pinned = winvd::is_pinned_window(hwnd).unwrap_or(false);
    let done = if pinned { winvd::unpin_window(hwnd) } else { winvd::pin_window(hwnd) };
    overlay::show_message(match (done, pinned) {
        (Err(_), _) => REFUSED,
        (_, true) => "Окно только на этом столе",
        (_, false) => "Окно на всех столах",
    });
}

/// То же для всех окон программы, включая будущие
fn toggle_pin_app() {
    let Some(hwnd) = active_window() else { return };
    let pinned = winvd::is_pinned_app(hwnd).unwrap_or(false);
    let done = if pinned { winvd::unpin_app(hwnd) } else { winvd::pin_app(hwnd) };
    overlay::show_message(match (done, pinned) {
        (Err(_), _) => REFUSED,
        (_, true) => "Программа больше не на всех столах",
        (_, false) => "Программа на всех столах",
    });
}

fn toggle_on_top() {
    let Some(hwnd) = active_window() else { return };
    unsafe {
        let on_top = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        let place = if on_top { HWND_NOTOPMOST } else { HWND_TOPMOST };
        let done = SetWindowPos(hwnd, place, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        overlay::show_message(match (done, on_top) {
            (Err(_), _) => REFUSED,
            (_, true) => "Окно больше не поверх всех",
            (_, false) => "Окно поверх всех",
        });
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
    if current_number() != Some(desktop) || is_cloaked(hwnd) {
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

pub fn activate(hwnd: HWND) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_to_neighbours() {
        assert_eq!(step(1, 3, true, false), Some(2));
        assert_eq!(step(2, 3, true, false), None);
        assert_eq!(step(2, 3, true, true), Some(0));
        assert_eq!(step(1, 3, false, false), Some(0));
        assert_eq!(step(0, 3, false, false), None);
        assert_eq!(step(0, 3, false, true), Some(2));
        assert_eq!(step(0, 1, true, true), None);
        assert_eq!(step(0, 1, false, true), None);
    }

    #[test]
    fn numbers_after_removing_a_desktop() {
        let all = |n, next| [0, 1, 2, 3].map(|desktop| after_removal(desktop, n, next));
        assert_eq!(all(2, 1), [0, 1, 1, 2]);
        assert_eq!(all(0, 1), [0, 0, 1, 2]);
        assert_eq!(all(3, 2), [0, 1, 2, 2]);
    }
}
