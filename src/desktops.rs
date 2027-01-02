//! Switching desktops, moving windows and returning the focus.
use crate::hotkeys::Action;
use crate::lang::tr;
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
const FOCUS_RETRY_MS: u32 = 10; // the desktop or the window is not ready yet, try again
const FOCUS_ATTEMPTS: u32 = 50;
const FOCUS_CHECK_MS: u32 = 50; // check whether Explorer itself has taken the focus

/// The window that gets the focus back once the desktop has really switched
#[derive(Clone, Copy)]
struct PendingFocus {
    hwnd: HWND,
    desktop: u32,
    attempts: u32,
}

thread_local! {
    /// current desktop: its number and permanent id (numbers change when desktops are moved and removed)
    static CURRENT: Cell<Option<(u32, GUID)>> = const { Cell::new(None) };
    static PREVIOUS: Cell<Option<GUID>> = const { Cell::new(None) };
    /// desktop -> the last active window on it
    static LAST_ACTIVE: RefCell<HashMap<GUID, HWND>> = RefCell::new(HashMap::new());
    /// the last window sent away, to bring it back
    static LAST_MOVED: Cell<Option<HWND>> = const { Cell::new(None) };
    /// a new switch overwrites the old record, which cancels an outdated return of the focus
    static PENDING: Cell<Option<PendingFocus>> = const { Cell::new(None) };
}

// ---- State of the desktops ----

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

/// The name given by the user; unnamed desktops have none
pub fn name(n: u32) -> Option<String> {
    winvd::get_desktop(n).get_name().ok().filter(|name| !name.is_empty())
}

/// The last known current desktop
pub fn known_current() -> Option<u32> {
    CURRENT.get().map(|(n, _)| n)
}

pub fn desktop_of(hwnd: HWND) -> Option<u32> {
    winvd::get_desktop_by_window(hwnd).ok()?.get_index().ok()
}

/// Whether desktop `n` exists. Creates it if “create missing desktops” is on
fn ensure_desktop(n: u32) -> bool {
    let mut count = count();
    if count > 0 && config::get().create_missing {
        while count <= n && count < MAX_DESKTOPS && winvd::create_desktop().is_ok() {
            count += 1;
        }
    }
    n < count
}

/// Watches the desktops through the registry: Explorer writes every switch, creation and
/// renaming there. The thread sleeps all the time, nothing is polled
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

/// The desktops have changed: perhaps switched not by us but by Win+Ctrl+arrow or the taskbar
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

// ---- Windows ----

/// The window is alive and not hidden. Windows on other desktops count too: to the system they are visible
fn exists(hwnd: HWND) -> bool {
    unsafe { IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() }
}

/// The window is not drawn now, for example because it is on another desktop
pub fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let out = &mut cloaked as *mut u32 as *mut c_void;
    unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, out, 4).is_ok() && cloaked != 0 }
}

fn active_window() -> Option<HWND> {
    let hwnd = unsafe { GetForegroundWindow() };
    (exists(hwnd) && !is_cloaked(hwnd) && !overview::is_overview(hwnd)).then_some(hwnd)
}

/// The window itself or its whole program is on all desktops
pub fn is_pinned(hwnd: HWND) -> bool {
    winvd::is_pinned_window(hwnd).unwrap_or(false) || winvd::is_pinned_app(hwnd).unwrap_or(false)
}

/// The active window if it is on `desktop`. While a switch is not finished, a window of
/// another desktop may still be the active one, leave it alone
fn active_window_on(desktop: u32) -> Option<HWND> {
    active_window().filter(|&hwnd| desktop_of(hwnd) == Some(desktop))
}

// ---- Actions ----

pub fn run(action: Action) {
    let Some((cur, id)) = current() else { return };
    remember(cur, id); // someone else may have just switched the desktop, and the news is still on its way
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
            if let Some(n) = target.filter(|&n| move_desktop(cur, n)) {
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

/// Remember which window was used on the current desktop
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

// ---- For the overview ----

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

/// Move any window; `n` right after the last desktop means a new one
pub fn move_to(hwnd: HWND, n: u32) -> bool {
    let moved =
        (n < count() || winvd::create_desktop().is_ok()) && winvd::move_window_to_desktop(n, &hwnd).is_ok();
    if moved {
        rules::settle(hwnd, n);
    }
    moved
}

/// Return the focus to the window last used on this desktop
fn focus_last(n: u32) {
    let last = id_of(n).and_then(|id| LAST_ACTIVE.with_borrow(|map| map.get(&id).copied()));
    if let Some(hwnd) = last {
        focus(hwnd, n);
    }
}

/// Remove the current desktop; its windows go to the next one
fn remove(cur: u32, id: GUID) {
    let Some(n) = neighbour(cur, cur == 0, false) else {
        overlay::show_message(tr("This is the only desktop"));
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

/// Remove any desktop from the overview. If it is the current one, we end up on the next one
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

/// Remove desktop `n`, send its windows to `next`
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

/// New number of `desktop` after desktop `n` was removed and its windows went to `next`
fn after_removal(desktop: u32, n: u32, next: u32) -> u32 {
    let desktop = if desktop == n { next } else { desktop };
    desktop - (desktop > n) as u32
}

/// Put desktop `from` in place `to`, the ones between them shift by one
pub fn move_desktop(from: u32, to: u32) -> bool {
    if !id_of(from).is_some_and(|id| reorder::move_desktop(id, to)) {
        return false;
    }
    rules::renumber(|desktop| after_move(desktop, from, to));
    if let Some((n, id)) = current() {
        remember(n, id);
    }
    true
}

/// New number of `desktop` after desktop `from` was put in place `to`
pub fn after_move(desktop: u32, from: u32, to: u32) -> u32 {
    match desktop {
        _ if desktop == from => to,
        _ if from < desktop && desktop <= to => desktop - 1,
        _ if to <= desktop && desktop < from => desktop + 1,
        _ => desktop,
    }
}

pub fn rename(n: u32, name: &str) {
    let _ = winvd::get_desktop(n).set_name(name);
}

fn arrive(n: u32) {
    if winvd::switch_desktop(n).is_ok() {
        overview::close(); // it has stayed on the old desktop
        overlay::show(n);
        if let Some(id) = id_of(n) {
            remember(n, id);
        }
    }
}

/// Move the active window to desktop `n` and stay on the current one
fn move_window(cur: u32, n: u32) {
    let Some(hwnd) = active_window_on(cur) else { return };
    if ensure_desktop(n) {
        let _ = winvd::move_window_to_desktop(n, &hwnd);
        LAST_MOVED.set(Some(hwnd));
        rules::settle(hwnd, n);
    }
}

/// “Send to the current desktop” means: bring back the window sent away last
fn recall(cur: u32) {
    if let Some(hwnd) = LAST_MOVED.get().filter(|&hwnd| exists(hwnd)) {
        let _ = winvd::move_window_to_desktop(cur, &hwnd);
        LAST_MOVED.set(None);
        focus(hwnd, cur);
        rules::settle(hwnd, cur);
    }
}

/// Move the active window to desktop `n` and go there with it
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

/// Send a newly opened window to its desktop. Ok(false) — it is already there or there is no such
/// desktop, Err — Windows does not know this window yet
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

pub fn refused() -> &'static str {
    tr("Windows does not allow controlling this window")
}

/// Show the active window on all desktops, or on one again
fn toggle_pin() {
    let Some(hwnd) = active_window() else { return };
    let pinned = winvd::is_pinned_window(hwnd).unwrap_or(false);
    let done = if pinned { winvd::unpin_window(hwnd) } else { winvd::pin_window(hwnd) };
    overlay::show_message(match (done, pinned) {
        (Err(_), _) => refused(),
        (_, true) => tr("The window is only on this desktop"),
        (_, false) => tr("The window is on all desktops"),
    });
}

/// The same for all windows of the program, future ones too
fn toggle_pin_app() {
    let Some(hwnd) = active_window() else { return };
    let pinned = winvd::is_pinned_app(hwnd).unwrap_or(false);
    let done = if pinned { winvd::unpin_app(hwnd) } else { winvd::pin_app(hwnd) };
    overlay::show_message(match (done, pinned) {
        (Err(_), _) => refused(),
        (_, true) => tr("The program is no longer on all desktops"),
        (_, false) => tr("The program is on all desktops"),
    });
}

fn toggle_on_top() {
    let Some(hwnd) = active_window() else { return };
    unsafe {
        let on_top = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        let place = if on_top { HWND_NOTOPMOST } else { HWND_TOPMOST };
        let done = SetWindowPos(hwnd, place, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        overlay::show_message(match (done, on_top) {
            (Err(_), _) => refused(),
            (_, true) => tr("The window is no longer on top"),
            (_, false) => tr("The window is on top of others"),
        });
    }
}

// ---- Focus ----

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
        // the window is closed, forget it
        LAST_ACTIVE.with_borrow_mut(|map| map.retain(|_, known| *known != hwnd));
        return;
    }
    // the window has gone to another desktop, do not pull it back with the focus
    if desktop_of(hwnd) != Some(desktop) {
        return;
    }
    if unsafe { GetForegroundWindow() } != hwnd {
        activate(hwnd);
    }
    // after a switch Explorer activates the top window itself and may get ahead of us;
    // one check a little later fixes that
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
        // Windows lets those change the active window who share input with the one active now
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

    #[test]
    fn numbers_after_moving_a_desktop() {
        let all = |from, to| [0, 1, 2, 3].map(|desktop| after_move(desktop, from, to));
        assert_eq!(all(0, 2), [2, 0, 1, 3]);
        assert_eq!(all(3, 1), [0, 2, 3, 1]);
        assert_eq!(all(1, 2), [0, 2, 1, 3]);
        assert_eq!(all(2, 2), [0, 1, 2, 3]);
    }
}
