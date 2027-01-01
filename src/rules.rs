//! Правила для программ: окно выбранной программы открывается на своём столе.
//!
//! О новых окнах сообщает сама Windows (так же их узнаёт панель задач), опроса нет.
//! Правило действует на первое окно программы и на те, что открылись сразу за ним:
//! второе окно браузера, открытое позже, остаётся там, где его открыли.
use crate::config::{self, Rule};
use crate::win::main_window;
use crate::{desktops, hotkeys, overlay, TIMER_RULES};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, TRUE};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Окна, открытые за это время после первого, тоже относятся к запуску программы
const STARTUP: Duration = Duration::from_secs(30);
/// Первые попытки частые, дальше раз в секунду: при входе в Windows Explorer ещё не готов
const QUICK_TRIES: u32 = 20;
const MAX_TRIES: u32 = 50;

struct Pending {
    hwnd: HWND,
    tries: u32,
    /// правило, когда программа уже опознана
    rule: Option<Rule>,
}

thread_local! {
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    /// все окна, которые уже видели: спрятанное и показанное снова — не новое
    static KNOWN: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
    /// программа -> когда открылось её первое окно
    static STARTED: RefCell<HashMap<String, Instant>> = RefCell::new(HashMap::new());
    static PENDING: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
}

pub fn shell_message() -> u32 {
    thread_local!(static MSG: u32 = unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) });
    MSG.with(|msg| *msg)
}

/// Начать или закончить следить за окнами по текущим настройкам
pub fn apply() {
    let wanted = !config::rules().is_empty() && !hotkeys::is_paused();
    if wanted == WATCHING.replace(wanted) {
        return;
    }
    unsafe {
        if wanted {
            KNOWN.set(top_windows().into_iter().map(|hwnd| hwnd.0 as isize).collect());
            let _ = RegisterShellHookWindow(main_window());
        } else {
            let _ = DeregisterShellHookWindow(main_window());
            PENDING.take();
        }
    }
}

pub fn on_shell_event(event: usize, hwnd: HWND) {
    if event as u32 != HSHELL_WINDOWCREATED || !WATCHING.get() {
        return;
    }
    let is_new = KNOWN.with_borrow_mut(|known| {
        if known.len() > 2000 {
            known.retain(|&hwnd| unsafe { IsWindow(HWND(hwnd as *mut c_void)) }.as_bool());
        }
        known.insert(hwnd.0 as isize)
    });
    if is_new {
        PENDING.with_borrow_mut(|list| list.push(Pending { hwnd, tries: 0, rule: None }));
        on_timer();
    }
}

/// Ещё раз пройти по окнам, которые пока не удалось опознать или перенести
pub fn on_timer() {
    let waiting: Vec<Pending> = PENDING.take().into_iter().filter_map(handle).collect();
    unsafe {
        match waiting.iter().map(|pending| pending.tries).min() {
            Some(tries) => {
                SetTimer(main_window(), TIMER_RULES, if tries < QUICK_TRIES { 50 } else { 1000 }, None);
            }
            None => {
                let _ = KillTimer(main_window(), TIMER_RULES);
            }
        }
    }
    PENDING.with_borrow_mut(|list| list.extend(waiting));
}

/// None — с окном закончили
fn handle(mut pending: Pending) -> Option<Pending> {
    let hwnd = pending.hwnd;
    pending.tries += 1;
    if pending.tries > MAX_TRIES || !unsafe { IsWindow(hwnd) }.as_bool() {
        return None;
    }
    if pending.rule.is_none() {
        let Some(exe) = exe_of(hwnd) else { return Some(pending) };
        let rule = config::rules().into_iter().find(|rule| rule.exe.eq_ignore_ascii_case(&exe))?;
        if !is_starting(&exe, hwnd) {
            return None;
        }
        pending.rule = Some(rule);
    }
    let rule = pending.rule.as_ref()?;
    match desktops::send_new_window(hwnd, rule.desktop) {
        Ok(moved) => {
            if moved {
                overlay::show_message(&format!("{} — стол {}", rule.name, rule.desktop + 1));
            }
            None
        }
        Err(()) => Some(pending),
    }
}

/// Программа только запускается: других окон у неё нет или первое открылось недавно
fn is_starting(exe: &str, hwnd: HWND) -> bool {
    let same = |other: &HWND| exe_of(*other).is_some_and(|name| name.eq_ignore_ascii_case(exe));
    let first = !top_windows().iter().any(|other| *other != hwnd && is_program_window(*other) && same(other));
    STARTED.with_borrow_mut(|started| {
        let key = exe.to_lowercase();
        if first {
            // заставка могла уже закрыться — отсчёт идёт от неё
            let since = started.entry(key).or_insert_with(Instant::now);
            if since.elapsed() > STARTUP {
                *since = Instant::now();
            }
            return true;
        }
        started.get(&key).is_some_and(|since| since.elapsed() < STARTUP)
    })
}

// ---- Открытые программы ----

fn top_windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        (*(list.0 as *mut Vec<HWND>)).push(hwnd);
        TRUE
    }
    let mut list: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut list as *mut _ as isize)) };
    list
}

/// Обычное окно программы, а не подсказка, меню или служебное
fn is_program_window(hwnd: HWND) -> bool {
    unsafe {
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        IsWindowVisible(hwnd).as_bool()
            && GetWindow(hwnd, GW_OWNER).is_err()
            && ex_style & WS_EX_TOOLWINDOW.0 == 0
            && GetWindowTextLengthW(hwnd) > 0
    }
}

/// Открытые сейчас программы: для каждой — правило «открываться там, где она сейчас»
pub fn open_programs() -> Vec<Rule> {
    let mut list: Vec<Rule> = Vec::new();
    for hwnd in top_windows().into_iter().filter(|hwnd| is_program_window(*hwnd)) {
        if process_of(hwnd) == std::process::id() {
            continue;
        }
        let Some(path) = path_of(hwnd) else { continue };
        let Some(exe) = file_name(&path) else { continue };
        if list.iter().any(|rule| rule.exe.eq_ignore_ascii_case(&exe)) {
            continue;
        }
        // у спрятанных системных окон стола нет
        let Some(desktop) = desktops::desktop_of(hwnd) else { continue };
        let name = description(&path).unwrap_or_else(|| exe.trim_end_matches(".exe").to_string());
        list.push(Rule { exe, name, desktop });
    }
    list.sort_by_key(|rule| rule.name.to_lowercase());
    list
}

fn exe_of(hwnd: HWND) -> Option<String> {
    file_name(&path_of(hwnd)?)
}

fn file_name(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_string_lossy().into_owned())
}

fn path_of(hwnd: HWND) -> Option<PathBuf> {
    let path = process_path(process_of(hwnd))?;
    if file_name(&path)?.eq_ignore_ascii_case("ApplicationFrameHost.exe") {
        // приложение из Магазина: рамка общая для всех, сама программа — внутри
        let inner = unsafe { FindWindowExW(hwnd, None, w!("Windows.UI.Core.CoreWindow"), None) }.ok()?;
        return process_path(process_of(inner));
    }
    Some(path)
}

fn process_of(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let read =
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        read.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&buffer[..len as usize])))
    }
}

/// Название программы из сведений о файле, например «Telegram Desktop»
fn description(path: &Path) -> Option<String> {
    let file = HSTRING::from(path.as_os_str());
    unsafe {
        let size = GetFileVersionInfoSizeW(&file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&file, 0, size, data.as_mut_ptr() as *mut c_void).ok()?;
        let query = |name: &str| {
            let (mut value, mut len) = (std::ptr::null_mut(), 0);
            let found = VerQueryValueW(data.as_ptr() as *const c_void, &HSTRING::from(name), &mut value, &mut len);
            (found.as_bool() && len > 0).then_some((value as *const u16, len as usize))
        };
        let (language, _) = query(r"\VarFileInfo\Translation")?;
        let (language, codepage) = (language.read_unaligned(), language.add(1).read_unaligned());
        let (text, len) = query(&format!(r"\StringFileInfo\{language:04x}{codepage:04x}\FileDescription"))?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        let text = text.trim_end_matches('\0').trim().to_string();
        (!text.is_empty()).then_some(text)
    }
}
