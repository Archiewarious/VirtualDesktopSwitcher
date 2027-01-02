//! Opening again the programs that were open before a restart or a power cut.
//!
//! session.ini always holds the programs whose windows are open now. After sign-in the ones that
//! have not started by themselves are offered in a small window, one button opens them all, and
//! the memory of places puts their windows on the right desktops.
mod window;

use crate::config::{self, Reopen};
use crate::win::main_window;
use crate::{desktops, places, rules, TIMER_SESSION};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer, SW_SHOWNORMAL};

const FILE: &str = "session.ini";
/// After sign-in some programs start by themselves, give them time
const SETTLE_MS: u32 = 20_000;
/// A program closed this long ago was closed by the user, not by the shutdown of Windows
const GRACE: Duration = Duration::from_secs(20);
/// The power may go out again before the user answers, so the old list stays in the file for a while
const KEEP: Duration = Duration::from_secs(600);
/// A pause between programs, so that they do not fight for the disk
const PAUSE: Duration = Duration::from_millis(700);
/// Programs from the Store are started by their id, not by the path
const STORE: &str = r"shell:AppsFolder\";

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    /// file name in lower case
    exe: String,
    /// full path, or the id of a program from the Store
    target: String,
    name: String,
}

struct Session {
    /// were open before the restart and have not been opened since
    waiting: Vec<Program>,
    /// open now; None — a program that makes no sense to open again
    open: BTreeMap<String, Option<Program>>,
    /// when we noticed that the program was closed
    gone: HashMap<String, Instant>,
    started: Instant,
    /// what the file contains
    saved: String,
}

thread_local!(static SESSION: RefCell<Session> = RefCell::new(load()));

fn is_on() -> bool {
    config::get().reopen != Reopen::Never
}

fn load() -> Session {
    let saved = if is_on() { config::read(FILE) } else { String::new() };
    Session { waiting: parse(&saved), saved, ..Session::new(Instant::now()) }
}

/// Start the countdown to the offer
pub fn start(after_sign_in: bool) {
    if after_sign_in && is_on() {
        unsafe { SetTimer(main_window(), TIMER_SESSION, SETTLE_MS, None) };
    }
}

pub fn on_timer() {
    if desktops::known_current().is_none() {
        return; // Explorer is not ready yet, try again later
    }
    let _ = unsafe { KillTimer(main_window(), TIMER_SESSION) };
    places::record();
    if waiting().is_empty() {
        return;
    }
    match config::get().reopen {
        Reopen::Never => {}
        Reopen::Ask => window::show(),
        Reopen::Always => open_all(),
    }
}

/// Programs that can be opened again
fn waiting() -> Vec<Program> {
    let list = SESSION.with_borrow(|session| session.waiting.clone());
    list.into_iter().filter(|program| program.command().is_some()).collect()
}

pub fn is_waiting() -> bool {
    !waiting().is_empty()
}

pub fn open_all() {
    window::close();
    let list = waiting();
    // starting a program may take long, and the hotkeys must not wait for it
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        for program in list {
            program.start();
            std::thread::sleep(PAUSE);
        }
    });
}

/// The user does not want them
fn forget_waiting() {
    window::close();
    SESSION.with_borrow_mut(|session| session.waiting.clear());
    save();
}

/// `shown` — programs with windows on the desktops, `is_open` tells whether a program has any window.
/// Returns true if it is worth looking again soon
pub fn record(shown: &HashMap<String, HWND>, is_open: impl Fn(&str) -> bool) -> bool {
    if !is_on() {
        return false;
    }
    let known: HashSet<String> = SESSION.with_borrow(|session| session.open.keys().cloned().collect());
    let new = shown.iter().filter(|(exe, _)| !known.contains(*exe));
    let new: Vec<_> = new.map(|(exe, hwnd)| (exe.clone(), Program::of(exe, *hwnd))).collect();
    let closing = SESSION.with_borrow_mut(|session| {
        session.open.extend(new);
        session.update(|exe| shown.contains_key(exe), is_open, Instant::now());
        !session.gone.is_empty()
    });
    save();
    window::refresh();
    closing
}

/// Windows is shutting down
pub fn on_shutdown() {
    if is_on() {
        SESSION.with_borrow_mut(|session| session.forget_closed(Instant::now()));
        save();
    }
}

fn save() {
    let changed = SESSION.with_borrow_mut(|session| {
        let text = session.to_ini(Instant::now());
        (text != session.saved).then(|| session.saved.clone_from(&text)).map(|_| text)
    });
    if let Some(text) = changed {
        config::write(FILE, &text);
    }
}

impl Session {
    fn new(started: Instant) -> Session {
        let (open, gone) = (BTreeMap::new(), HashMap::new());
        Session { waiting: Vec::new(), open, gone, started, saved: String::new() }
    }

    fn update(&mut self, is_shown: impl Fn(&str) -> bool, is_open: impl Fn(&str) -> bool, now: Instant) {
        self.waiting.retain(|program| !is_shown(&program.exe));
        for exe in self.open.keys() {
            if is_shown(exe) {
                self.gone.remove(exe);
            } else if !is_open(exe) {
                self.gone.entry(exe.clone()).or_insert(now);
            }
        }
        self.forget_closed(now);
    }

    fn forget_closed(&mut self, now: Instant) {
        let gone = &mut self.gone;
        self.open.retain(|exe, _| !gone.get(exe).is_some_and(|since| now.duration_since(*since) >= GRACE));
        gone.retain(|exe, _| self.open.contains_key(exe));
    }

    /// “telegram.exe|C:\Telegram\Telegram.exe|Telegram Desktop”: file, what to start, name
    fn to_ini(&self, now: Instant) -> String {
        let waiting = self.waiting.iter().filter(|_| now.duration_since(self.started) < KEEP);
        let programs = self.open.values().flatten().chain(waiting);
        programs.map(|Program { exe, target, name }| format!("{exe}|{target}|{name}\r\n")).collect()
    }
}

fn parse(text: &str) -> Vec<Program> {
    let program = |line: &str| {
        let mut parts = line.splitn(3, '|').map(|part| part.trim().to_string());
        let (exe, target, name) = (parts.next()?, parts.next()?, parts.next()?);
        (!exe.is_empty() && !target.is_empty() && !name.is_empty()).then_some(Program { exe, target, name })
    };
    text.lines().filter_map(program).collect()
}

impl Program {
    /// None — there is no sense in opening it again
    fn of(exe: &str, hwnd: HWND) -> Option<Program> {
        let process = rules::program_process(hwnd)?;
        let path = rules::process_path(process)?;
        let folder = |name: &str| std::env::var_os(name).map(PathBuf::from);
        let skipped: Vec<PathBuf> = ["SystemRoot", "TEMP"].into_iter().filter_map(folder).collect();
        if !is_worth_opening(&path, &skipped) {
            return None;
        }
        let target = match store_id(process) {
            Some(id) => format!("{STORE}{id}"),
            None => path.to_str()?.to_string(),
        };
        Some(Program { exe: exe.to_string(), target, name: rules::program_name(&path, exe) })
    }

    /// Desktop where its window will open
    fn desktop(&self) -> Option<u32> {
        let rule = config::rules().into_iter().find(|rule| rule.exe.eq_ignore_ascii_case(&self.exe));
        rule.map(|rule| rule.desktop).or_else(|| places::of(&self.exe))
    }

    /// File and arguments; None — the program is no longer there
    fn command(&self) -> Option<(PathBuf, String)> {
        let path = PathBuf::from(&self.target);
        if self.target.starts_with(STORE) {
            return Some((path, String::new()));
        }
        // Discord and the like live in folders with version numbers, their updater knows the last one
        let file = path.file_name()?.to_string_lossy();
        if let Some(updater) = updater_of(&path).filter(|updater| updater.exists()) {
            return Some((updater, format!("--processStart \"{file}\"")));
        }
        path.exists().then_some((path, String::new()))
    }

    fn start(&self) {
        let Some((file, arguments)) = self.command() else { return };
        let folder = file.parent().unwrap_or(Path::new("")).as_os_str();
        let (file, arguments, folder) =
            (HSTRING::from(file.as_os_str()), HSTRING::from(arguments), HSTRING::from(folder));
        unsafe { ShellExecuteW(None, w!("open"), &file, &arguments, &folder, SW_SHOWNORMAL) };
    }
}

/// …\Discord\app-1.0.9\Discord.exe -> …\Discord\Update.exe
fn updater_of(path: &Path) -> Option<PathBuf> {
    let folder = path.parent()?;
    let versioned = folder.file_name()?.to_string_lossy().starts_with("app-");
    versioned.then(|| folder.with_file_name("Update.exe"))
}

/// Not system tools, not installers and not interpreters, whose windows belong to a script
fn is_worth_opening(path: &Path, skipped: &[PathBuf]) -> bool {
    let lower = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
    let file = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let interpreters = ["python", "java", "node.exe", "autohotkey"];
    !interpreters.iter().any(|name| file.starts_with(name))
        && !skipped.iter().any(|folder| lower(path).starts_with(lower(folder)))
}

fn store_id(process: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let mut id = [0u16; 200];
        let mut len = id.len() as u32;
        let result = GetApplicationUserModelId(process, &mut len, PWSTR(id.as_mut_ptr()));
        let _ = CloseHandle(process);
        // the length includes the final zero
        result.is_ok().then(|| String::from_utf16_lossy(&id[..len as usize - 1]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(exe: &str) -> Program {
        Program { exe: exe.into(), target: format!(r"C:\{exe}"), name: exe.to_uppercase() }
    }

    fn session(waiting: &[&str], open: &[&str]) -> Session {
        let mut session = Session::new(Instant::now());
        session.waiting = waiting.iter().map(|exe| program(exe)).collect();
        session.open = open.iter().map(|exe| (exe.to_string(), Some(program(exe)))).collect();
        session
    }

    fn names(list: &[Program]) -> Vec<&str> {
        list.iter().map(|program| program.exe.as_str()).collect()
    }

    #[test]
    fn saved_session_reads_back() {
        let mut session = session(&["b.exe"], &["a.exe"]);
        session.open.insert("cmd.exe".into(), None);
        let list = parse(&session.to_ini(session.started));
        assert_eq!(list, [program("a.exe"), program("b.exe")]);
        assert_eq!(parse("a.exe|C:\\a.exe|A | B")[0].name, "A | B");
        assert_eq!(parse("\na.exe\na.exe|C:\\a.exe\n|x|y\na.exe||A\n"), []);
    }

    #[test]
    fn waiting_programs_leave_the_file_after_a_while() {
        let session = session(&["b.exe"], &["a.exe"]);
        assert_eq!(names(&parse(&session.to_ini(session.started + KEEP / 2))), ["a.exe", "b.exe"]);
        assert_eq!(names(&parse(&session.to_ini(session.started + KEEP))), ["a.exe"]);
    }

    #[test]
    fn opened_program_waits_no_more() {
        let mut session = session(&["a.exe", "b.exe"], &[]);
        session.update(|exe| exe == "a.exe", |exe| exe == "a.exe", session.started);
        assert_eq!(names(&session.waiting), ["b.exe"]);
    }

    #[test]
    fn only_programs_closed_by_the_user_are_forgotten() {
        let (mut session, never) = (session(&[], &["a.exe", "b.exe", "c.exe"]), |_: &str| false);
        let now = session.started;
        // c.exe has a window, but Windows did not say where it is
        let is_open = |exe: &str| exe != "a.exe";
        session.update(|exe| exe == "b.exe", is_open, now);
        session.update(|exe| exe == "b.exe", is_open, now + GRACE);
        assert_eq!(session.open.keys().collect::<Vec<_>>(), ["b.exe", "c.exe"]);
        // the shutdown closes the rest one by one
        session.update(never, never, now + GRACE * 2);
        session.forget_closed(now + GRACE * 2 + GRACE / 2);
        assert_eq!(session.open.len(), 2);
        assert_eq!(session.gone.len(), 2);
    }

    #[test]
    fn programs_with_an_updater() {
        let path = Path::new(r"C:\Users\x\Discord\app-1.0.9\Discord.exe");
        assert_eq!(updater_of(path), Some(PathBuf::from(r"C:\Users\x\Discord\Update.exe")));
        assert_eq!(updater_of(Path::new(r"C:\Program Files\App\app.exe")), None);
    }

    #[test]
    fn system_tools_and_scripts_are_skipped() {
        let skipped = [PathBuf::from(r"C:\WINDOWS"), PathBuf::from(r"C:\Temp")];
        let worth = |path: &str| is_worth_opening(Path::new(path), &skipped);
        assert!(worth(r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
        assert!(worth(r"C:\Windows.old\app.exe"));
        assert!(!worth(r"C:\Windows\System32\cmd.exe"));
        assert!(!worth(r"c:\temp\setup.exe"));
        assert!(!worth(r"D:\Python312\pythonw.exe"));
    }
}
