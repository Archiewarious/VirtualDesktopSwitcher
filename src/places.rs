//! Memory of places: which desktop each open program is on.
//!
//! After a restart programs open on the same desktops. The record updates itself when windows
//! are opened, closed and moved, so it survives a sudden power cut too.
//! places.ini holds only file names of programs and desktop numbers.
use crate::win::{is_program_window, main_window, process_of, top_windows};
use crate::config::Reopen;
use crate::{config, desktops, rules, session, TIMER_PLACES};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

const FILE: &str = "places.ini";
/// A pause before writing: a window may be opened and moved right away
const DELAY_MS: u32 = 3000;
/// The place of a closed program is not forgotten at once: at shutdown Windows closes them one
/// by one, and after an update a program restarts by itself
const GRACE: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Places {
    /// program -> desktop. There is no record if its windows are on different desktops
    desks: BTreeMap<String, u32>,
    /// programs that have been open at some point since we started
    seen: HashSet<String>,
    /// when we noticed that the program was closed
    gone: HashMap<String, Instant>,
}

thread_local! {
    static PLACES: RefCell<Places> =
        RefCell::new(Places { desks: parse(&config::read(FILE)), ..Default::default() });
    static SCHEDULED: Cell<bool> = const { Cell::new(false) };
    static FROZEN: Cell<bool> = const { Cell::new(false) };
}

/// Folders are opened anywhere and briefly, File Explorer has no desktop of its own
pub fn has_no_place(exe: &str) -> bool {
    exe.eq_ignore_ascii_case("explorer.exe")
}

/// Where the program was last time
pub fn of(exe: &str) -> Option<u32> {
    if !config::get().remember {
        return None;
    }
    PLACES.with_borrow(|places| places.of(&exe.to_lowercase(), Instant::now()))
}

/// Whether windows are watched for the memory of places or of open programs
pub fn is_recorded() -> bool {
    config::get().remember || config::get().reopen != Reopen::Never
}

/// Windows may have changed, write down where they are soon
pub fn schedule() {
    if is_recorded() && !SCHEDULED.replace(true) {
        unsafe { SetTimer(main_window(), TIMER_PLACES, DELAY_MS, None) };
    }
}

pub fn on_timer() {
    let _ = unsafe { KillTimer(main_window(), TIMER_PLACES) };
    SCHEDULED.set(false);
    if rules::is_moving_windows() {
        schedule();
    } else {
        record();
    }
}

/// Windows is shutting down: now it closes the windows, not the user
pub fn freeze(on: bool) {
    if on && !FROZEN.get() {
        session::on_shutdown();
    }
    FROZEN.set(on);
}

pub fn record() {
    if FROZEN.get() {
        return;
    }
    // ask Windows first: while it answers, messages come here
    let current = desktops::known_current();
    let windows = top_windows();
    let mut open: HashMap<String, Vec<u32>> = HashMap::new();
    let mut shown: HashMap<String, HWND> = HashMap::new();
    for &hwnd in windows.iter().filter(|hwnd| is_program_window(**hwnd)) {
        if process_of(hwnd) == std::process::id() {
            continue;
        }
        let Some(exe) = rules::exe_of(hwnd).filter(|exe| !has_no_place(exe)) else { continue };
        let exe = exe.to_lowercase();
        // hidden on its own desktop means a “ghost”, it is not on the screen
        let desktop = desktops::desktop_of(hwnd)
            .filter(|desktop| Some(*desktop) != current || !desktops::is_cloaked(hwnd));
        if desktop.is_some() {
            shown.insert(exe.clone(), hwnd);
        }
        open.entry(exe).or_default().extend(desktop);
    }
    if session::record(&shown, |exe| open.contains_key(exe)) {
        schedule();
    }
    if !config::get().remember {
        return;
    }
    let missing = PLACES.with_borrow(|places| places.desks.keys().any(|exe| !open.contains_key(exe)));
    // the program has closed its window to the tray but is running
    let running: HashSet<String> = if missing {
        windows.iter().filter_map(|hwnd| rules::exe_of(*hwnd)).map(|exe| exe.to_lowercase()).collect()
    } else {
        HashSet::new()
    };
    let changed = PLACES.with_borrow_mut(|places| {
        let old = places.desks.clone();
        places.update(&open, &running, Instant::now());
        (places.desks != old).then(|| to_ini(&places.desks))
    });
    if let Some(text) = changed {
        config::write(FILE, &text);
    }
}

impl Places {
    fn is_forgotten(&self, exe: &str, now: Instant) -> bool {
        self.gone.get(exe).is_some_and(|since| now.duration_since(*since) >= GRACE)
    }

    fn of(&self, exe: &str, now: Instant) -> Option<u32> {
        self.desks.get(exe).copied().filter(|_| !self.is_forgotten(exe, now))
    }

    /// `open` — desktops of the visible windows of each program; empty — Windows did not say where they are
    fn update(&mut self, open: &HashMap<String, Vec<u32>>, running: &HashSet<String>, now: Instant) {
        for (exe, desks) in open {
            self.seen.insert(exe.clone());
            match desks.as_slice() {
                [] => {}
                [first, rest @ ..] if rest.iter().all(|desk| desk == first) => {
                    self.desks.insert(exe.clone(), *first);
                }
                _ => {
                    self.desks.remove(exe);
                }
            }
        }
        for exe in self.desks.keys() {
            if open.contains_key(exe) || running.contains(exe) {
                self.gone.remove(exe);
            } else if self.seen.contains(exe) {
                // programs not opened yet after a restart stay in the record
                self.gone.entry(exe.clone()).or_insert(now);
            }
        }
        let forgotten: Vec<String> =
            self.desks.keys().filter(|exe| self.is_forgotten(exe, now)).cloned().collect();
        for exe in forgotten {
            self.desks.remove(&exe);
            self.gone.remove(&exe);
        }
    }
}

/// “telegram.exe=1”: the program and the desktop number, from one
fn to_ini(desks: &BTreeMap<String, u32>) -> String {
    desks.iter().map(|(exe, desk)| format!("{exe}={}\r\n", desk + 1)).collect()
}

fn parse(text: &str) -> BTreeMap<String, u32> {
    let line = |line: &str| {
        // a file name can contain “=” too
        let (exe, desk) = line.rsplit_once('=')?;
        Some((exe.trim().to_lowercase(), desk.trim().parse::<u32>().ok()?.checked_sub(1)?))
    };
    text.lines().filter_map(line).filter(|(exe, _)| !exe.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(list: &[(&str, &[u32])]) -> HashMap<String, Vec<u32>> {
        list.iter().map(|(exe, desks)| (exe.to_string(), desks.to_vec())).collect()
    }

    fn loaded(text: &str) -> Places {
        Places { desks: parse(text), ..Default::default() }
    }

    #[test]
    fn saved_places_read_back() {
        let desks = parse("Telegram.exe=1\r\na=b.exe=3\r\n=2\r\nbad.exe=0\r\nbad.exe=x\r\nnothing");
        assert_eq!(desks, BTreeMap::from([("telegram.exe".into(), 0), ("a=b.exe".into(), 2)]));
        assert_eq!(parse(&to_ini(&desks)), desks);
    }

    #[test]
    fn programs_not_opened_after_restart_keep_their_desktops() {
        let (mut places, now) = (loaded("a.exe=1\nb.exe=3"), Instant::now());
        places.update(&open(&[("a.exe", &[0])]), &HashSet::new(), now);
        places.update(&open(&[("a.exe", &[4])]), &HashSet::new(), now + GRACE * 100);
        assert_eq!(places.desks, parse("a.exe=5\nb.exe=3"));
    }

    #[test]
    fn closed_program_is_forgotten_after_a_minute() {
        let (mut places, now) = (Places::default(), Instant::now());
        places.update(&open(&[("a.exe", &[2, 2])]), &HashSet::new(), now);
        assert_eq!(places.of("a.exe", now), Some(2));
        // no window, but the program stays in the tray
        places.update(&open(&[]), &HashSet::from(["a.exe".into()]), now);
        places.update(&open(&[]), &HashSet::new(), now + GRACE * 2);
        assert_eq!(places.of("a.exe", now + GRACE * 2), Some(2));
        assert_eq!(places.of("a.exe", now + GRACE * 3), None);
        places.update(&open(&[]), &HashSet::new(), now + GRACE * 3);
        assert!(places.desks.is_empty());
        places.update(&open(&[("a.exe", &[1])]), &HashSet::new(), now + GRACE * 4);
        assert_eq!(places.of("a.exe", now + GRACE * 4), Some(1));
    }

    #[test]
    fn unknown_and_different_desktops() {
        let (mut places, now) = (loaded("a.exe=2\nb.exe=2"), Instant::now());
        // Explorer is restarting and does not say where the windows are
        places.update(&open(&[("a.exe", &[]), ("b.exe", &[])]), &HashSet::new(), now);
        assert_eq!(places.desks, parse("a.exe=2\nb.exe=2"));
        places.update(&open(&[("a.exe", &[1, 3]), ("b.exe", &[1])]), &HashSet::new(), now);
        assert_eq!(places.desks, parse("b.exe=2"));
    }
}
