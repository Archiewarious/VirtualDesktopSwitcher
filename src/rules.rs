//! Rules for programs: a window of the chosen program opens on its own desktop.
//!
//! Windows itself reports new windows (the taskbar learns about them the same way), no polling.
//! A rule covers the first window of a program and the ones opened right after it:
//! a second browser window opened later stays where it was opened.
//! Without a rule the program returns to where it was before the restart (places.rs).
use crate::config::{self, Rule};
use crate::lang::fill;
use crate::win::{is_program_window, main_window, process_of, top_windows};
use crate::{desktops, hotkeys, overlay, places, settings, TIMER_RULES};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Windows opened within this time after the first one also belong to the start of the program
const STARTUP: Duration = Duration::from_secs(30);
/// The first tries are frequent, then once a second: at sign-in Explorer is not ready yet
const QUICK_TRIES: u32 = 20;
const MAX_TRIES: u32 = 50;

struct Pending {
    hwnd: HWND,
    tries: u32,
    /// name and desktop, once the program is recognized
    target: Option<(String, u32)>,
}

thread_local! {
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    /// all windows seen so far: one that was hidden and shown again is not new
    static KNOWN: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
    /// program -> when its first window opened
    static STARTED: RefCell<HashMap<String, Instant>> = RefCell::new(HashMap::new());
    static PENDING: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
}

pub fn shell_message() -> u32 {
    thread_local!(static MSG: u32 = unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) });
    MSG.with(|msg| *msg)
}

/// Right after sign-in some programs could have opened before us
pub fn start(after_sign_in: bool) {
    apply();
    if !after_sign_in || !WATCHING.get() {
        return;
    }
    let open: Vec<HWND> = top_windows().into_iter().filter(|hwnd| is_program_window(*hwnd)).collect();
    STARTED.with_borrow_mut(|started| {
        let names = open.iter().filter_map(|hwnd| exe_of(*hwnd));
        started.extend(names.map(|exe| (exe.to_lowercase(), Instant::now())));
    });
    PENDING.with_borrow_mut(|list| {
        list.extend(open.into_iter().map(|hwnd| Pending { hwnd, tries: 0, target: None }));
    });
    on_timer();
}

/// Start or stop watching windows according to the current settings
pub fn apply() {
    places::schedule();
    let wanted = (places::is_recorded() || !config::rules().is_empty()) && !hotkeys::is_paused();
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
    if !WATCHING.get() {
        return;
    }
    // for full-screen windows the highest bit is added to the event code
    if let HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED | HSHELL_WINDOWACTIVATED = event as u32 & 0x7FFF {
        places::schedule();
    }
    if event as u32 != HSHELL_WINDOWCREATED {
        return;
    }
    let is_new = KNOWN.with_borrow_mut(|known| {
        if known.len() > 2000 {
            known.retain(|&hwnd| unsafe { IsWindow(HWND(hwnd as *mut c_void)) }.as_bool());
        }
        known.insert(hwnd.0 as isize)
    });
    if is_new {
        PENDING.with_borrow_mut(|list| list.push(Pending { hwnd, tries: 0, target: None }));
        on_timer();
    }
}

/// Go through the windows again that could not be recognized or moved yet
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

pub fn is_moving_windows() -> bool {
    PENDING.with_borrow(|list| !list.is_empty())
}

/// None — done with the window
fn handle(mut pending: Pending) -> Option<Pending> {
    let hwnd = pending.hwnd;
    pending.tries += 1;
    if pending.tries > MAX_TRIES || !unsafe { IsWindow(hwnd) }.as_bool() {
        return None;
    }
    if pending.target.is_none() {
        let Some(path) = path_of(hwnd) else { return Some(pending) };
        let exe = file_name(&path)?;
        let rule = config::rules().into_iter().find(|rule| rule.exe.eq_ignore_ascii_case(&exe));
        let target = match rule {
            Some(rule) => (rule.name, rule.desktop),
            None => places::of(&exe).map(|desktop| (program_name(&path, &exe), desktop))?,
        };
        if !is_starting(&exe, hwnd) {
            return None;
        }
        pending.target = Some(target);
    }
    let (name, desktop) = pending.target.as_ref()?;
    match desktops::send_new_window(hwnd, *desktop) {
        Ok(moved) => {
            if moved {
                overlay::show_message(&fill("{} — desktop {}", &[&name, &(desktop + 1)]));
            }
            None
        }
        Err(()) => Some(pending),
    }
}

/// The program is just starting: it has no other windows or the first one opened recently.
/// A splash screen does not count: without a network it can stay for a long time
fn is_starting(exe: &str, hwnd: HWND) -> bool {
    let first = !windows_of(exe).any(|other| other != hwnd && is_resizable(other));
    STARTED.with_borrow_mut(|started| {
        let key = exe.to_lowercase();
        if first {
            // the splash screen may have closed already, count from it
            let since = started.entry(key).or_insert_with(Instant::now);
            if since.elapsed() > STARTUP {
                *since = Instant::now();
            }
            return true;
        }
        started.get(&key).is_some_and(|since| since.elapsed() < STARTUP)
    })
}

/// The user put a window on a desktop: from now on the program opens there
pub fn settle(hwnd: HWND, desktop: u32) {
    places::schedule();
    if !config::get().remember {
        return;
    }
    let Some(path) = path_of(hwnd) else { return };
    let Some(exe) = file_name(&path).filter(|exe| !places::has_no_place(exe)) else { return };
    let mut rules = config::rules();
    let known = rules.iter().position(|rule| rule.exe.eq_ignore_ascii_case(&exe));
    if known.is_some_and(|index| rules[index].desktop == desktop) {
        return;
    }
    // other windows of the program are on other desktops, so it has no common one
    let elsewhere = |other| desktops::desktop_of(other).is_some_and(|n| n != desktop);
    if windows_of(&exe).any(|other| other != hwnd && elsewhere(other)) {
        return;
    }
    match known {
        Some(index) => rules[index].desktop = desktop,
        None => rules.push(Rule { name: program_name(&path, &exe), exe, desktop }),
    }
    config::set_rules(rules);
    apply();
    settings::on_rules_changed();
}

/// Desktops were removed or reordered: the rules follow their desktops
pub fn renumber(new_number: impl Fn(u32) -> u32) {
    let old = config::rules();
    let mut rules = old.clone();
    rules.iter_mut().for_each(|rule| rule.desktop = new_number(rule.desktop));
    if rules != old {
        config::set_rules(rules);
        settings::on_rules_changed();
    }
}

// ---- Open programs ----

fn windows_of(exe: &str) -> impl Iterator<Item = HWND> + '_ {
    let same = move |hwnd: &HWND| exe_of(*hwnd).is_some_and(|name| name.eq_ignore_ascii_case(exe));
    top_windows().into_iter().filter(|hwnd| is_program_window(*hwnd)).filter(same)
}

fn is_resizable(hwnd: HWND) -> bool {
    unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 }
}

/// Programs open now, each as a rule “open where it is now”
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
        // hidden system windows have no desktop
        let Some(desktop) = desktops::desktop_of(hwnd) else { continue };
        list.push(Rule { name: program_name(&path, &exe), exe, desktop });
    }
    list.sort_by_key(|rule| rule.name.to_lowercase());
    list
}

pub fn exe_of(hwnd: HWND) -> Option<String> {
    file_name(&path_of(hwnd)?)
}

fn file_name(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_string_lossy().into_owned())
}

fn path_of(hwnd: HWND) -> Option<PathBuf> {
    process_path(program_process(hwnd)?)
}

pub fn program_process(hwnd: HWND) -> Option<u32> {
    let process = process_of(hwnd);
    if file_name(&process_path(process)?)?.eq_ignore_ascii_case("ApplicationFrameHost.exe") {
        // an app from the Store: the frame is shared by all of them, the program itself is inside
        let inner = unsafe { FindWindowExW(hwnd, None, w!("Windows.UI.Core.CoreWindow"), None) }.ok()?;
        return Some(process_of(inner));
    }
    Some(process)
}

pub fn process_path(pid: u32) -> Option<PathBuf> {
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

pub fn program_name(path: &Path, exe: &str) -> String {
    description(path).unwrap_or_else(|| exe.trim_end_matches(".exe").to_string())
}

/// Name of the program from the file details, for example “Telegram Desktop”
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
