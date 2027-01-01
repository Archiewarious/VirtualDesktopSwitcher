//! Колесо мыши над панелью задач листает столы.
//!
//! Мышиный хук видит каждое движение мыши, поэтому он живёт в отдельном потоке с высоким
//! приоритетом и запускается, только когда настройка включена.
use crate::hotkeys::{self, Action};
use crate::win::{instance, main_window};
use crate::{config, desktops, WM_WHEEL};
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::mpsc;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const NOTCH: i32 = 120;

static TARGET: AtomicIsize = AtomicIsize::new(0);
thread_local! {
    static THREAD: Cell<Option<u32>> = const { Cell::new(None) };
    /// недокрученный остаток: тачпад присылает колесо мелкими долями
    static REST: Cell<i32> = const { Cell::new(0) };
}

/// Запустить или остановить по текущим настройкам
pub fn apply() {
    let wanted = config::get().wheel && !hotkeys::is_paused();
    match THREAD.get() {
        None if wanted => THREAD.set(start()),
        Some(thread) if !wanted => {
            THREAD.set(None);
            let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        }
        _ => {}
    }
}

fn start() -> Option<u32> {
    TARGET.store(main_window().0 as isize, Relaxed);
    let (ready, started) = mpsc::channel();
    std::thread::spawn(move || unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let Ok(hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(hook_proc), instance(), 0) else {
            let _ = ready.send(None);
            return;
        };
        let mut msg = MSG::default();
        // создаёт очередь сообщений до того, как главный поток узнает id
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let _ = ready.send(Some(GetCurrentThreadId()));
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {}
        let _ = UnhookWindowsHookEx(hook);
    });
    started.recv().ok().flatten()
}

unsafe extern "system" fn hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && wp.0 as u32 == WM_MOUSEWHEEL {
        let event = &*(lp.0 as *const MSLLHOOKSTRUCT);
        // колесо с Ctrl, Alt или Win — это чужие команды, например лупа
        if hotkeys::held_mods() == 0 && is_over_taskbar(event.pt) {
            let delta = (event.mouseData >> 16) as i16;
            let target = HWND(TARGET.load(Relaxed) as *mut c_void);
            let _ = PostMessageW(target, WM_WHEEL, WPARAM(0), LPARAM(delta as isize));
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

/// Панель задач без области значков: там колесо уже меняет громкость
unsafe fn is_over_taskbar(point: POINT) -> bool {
    let root = GetAncestor(WindowFromPoint(point), GA_ROOT);
    let mut class = [0u16; 32];
    let len = GetClassNameW(root, &mut class) as usize;
    let class = String::from_utf16_lossy(&class[..len]);
    if class != "Shell_TrayWnd" && class != "Shell_SecondaryTrayWnd" {
        return false;
    }
    let mut icons = RECT::default();
    let found = FindWindowExW(root, None, w!("TrayNotifyWnd"), None)
        .and_then(|icons_window| GetWindowRect(icons_window, &mut icons));
    let inside = (icons.left..icons.right).contains(&point.x) && (icons.top..icons.bottom).contains(&point.y);
    found.is_err() || !inside
}

pub fn on_wheel(delta: i32) {
    let turned = REST.get() + delta;
    REST.set(turned % NOTCH);
    for _ in 0..(turned / NOTCH).abs() {
        desktops::run(if turned > 0 { Action::Left } else { Action::Right });
    }
}
