//! Registration of hotkeys.
//!
//! The usual way is RegisterHotKey. If another program already holds the combination, a keyboard
//! hook catches it (AutoHotkey did the same). RegisterHotKey cannot do combinations of modifiers
//! alone, such as Win + Alt, so the hook catches them too.
use crate::config::{self, Config, Hotkey};
use crate::lang::{fill, tr};
use crate::win::{instance, main_window};
use crate::{rules, tray, wheel, WM_HOOK_HOTKEY};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::sync::{mpsc, RwLock};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::NIIF_ERROR;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const ALT: u32 = MOD_ALT.0;
pub const CTRL: u32 = MOD_CONTROL.0;
pub const SHIFT: u32 = MOD_SHIFT.0;
pub const WIN: u32 = MOD_WIN.0;
/// Instead of a key code: modifiers alone
pub const MODS_ONLY: u32 = 0xFF;
/// A code that no keyboard has
pub const MASK_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// Desktop numbers start from zero
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Switch(u32),
    Move(u32),
    Follow(u32),
    /// grid of all desktops
    Overview,
    Previous,
    Left,
    Right,
    /// go to the next desktop together with the window
    WindowLeft,
    WindowRight,
    Pin,
    PinApp,
    OnTop,
    Create,
    Remove,
    Rename,
    /// swap the desktop with the one next to it
    ShiftLeft,
    ShiftRight,
}

/// Actions with a single key and their names in settings.ini
pub const SINGLE: [(Action, &str); 14] = [
    (Action::Overview, "Overview"),
    (Action::Previous, "Previous"),
    (Action::Left, "Left"),
    (Action::Right, "Right"),
    (Action::WindowLeft, "WindowLeft"),
    (Action::WindowRight, "WindowRight"),
    (Action::Pin, "Pin"),
    (Action::PinApp, "PinApp"),
    (Action::OnTop, "OnTop"),
    (Action::Create, "NewDesktop"),
    (Action::Remove, "RemoveDesktop"),
    (Action::Rename, "RenameDesktop"),
    (Action::ShiftLeft, "DesktopLeft"),
    (Action::ShiftRight, "DesktopRight"),
];

/// Place of the action in SINGLE and in Config::keys
pub fn key_index(action: Action) -> usize {
    SINGLE.iter().position(|(known, _)| *known == action).expect("an action with a single key")
}

fn bindings(c: &Config) -> Vec<(Hotkey, Action)> {
    let mut list = Vec::with_capacity(27 + SINGLE.len());
    for n in 0..9 {
        let key = '1' as u32 + n;
        list.push((Hotkey { mods: c.switch_mods, key }, Action::Switch(n)));
        list.push((Hotkey { mods: c.move_mods, key }, Action::Move(n)));
        list.push((Hotkey { mods: c.follow_mods, key }, Action::Follow(n)));
    }
    let single = c.keys.iter().zip(SINGLE).filter(|(hotkey, _)| hotkey.key != 0);
    list.extend(single.map(|(hotkey, (action, _))| (*hotkey, action)));
    list
}

/// Combinations that would start two actions at once
pub fn has_conflict(c: &Config) -> bool {
    let list = bindings(c);
    list.iter().enumerate().any(|(i, (hotkey, _))| list[..i].iter().any(|(other, _)| other == hotkey))
}

thread_local! {
    /// id of a hotkey is its number in this list
    static ACTIVE: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
    static PAUSED: Cell<bool> = const { Cell::new(false) };
    /// thread of the keyboard hook, if it is running
    static HOOK_THREAD: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Combinations for the hook and their ids
static HOOKED: RwLock<Vec<(Hotkey, usize)>> = RwLock::new(Vec::new());
/// Swallowed presses: their releases must not reach windows either
static SWALLOWED: [AtomicBool; 256] = [const { AtomicBool::new(false) }; 256];
static HOOK_TARGET: AtomicIsize = AtomicIsize::new(0);

pub fn is_paused() -> bool {
    PAUSED.get()
}

pub fn toggle_pause() {
    PAUSED.set(!PAUSED.get());
    apply();
    wheel::apply();
    rules::apply();
}

pub fn action(id: usize) -> Option<Action> {
    ACTIVE.with_borrow(|list| list.get(id).copied())
}

/// Register the hotkeys again from the current settings
pub fn apply() {
    clear();
    if is_paused() {
        return;
    }
    let list = bindings(&config::get());
    let mut taken = Vec::new();
    for (id, (hotkey, action)) in list.iter().enumerate() {
        // holding the key repeats only the step to the left or right
        let repeat = matches!(action, Action::Left | Action::Right);
        let mods = HOT_KEY_MODIFIERS(hotkey.mods) | if repeat { HOT_KEY_MODIFIERS(0) } else { MOD_NOREPEAT };
        if hotkey.key == MODS_ONLY
            || unsafe { RegisterHotKey(main_window(), id as i32, mods, hotkey.key) }.is_err()
        {
            taken.push((*hotkey, id));
        }
    }
    ACTIVE.set(list.into_iter().map(|(_, action)| action).collect());
    if !taken.is_empty() {
        let names: Vec<String> = taken.iter().map(|(hotkey, _)| describe(*hotkey)).collect();
        *HOOKED.write().unwrap() = taken;
        if !start_hook() {
            tray::notify(&fill("Could not assign:\n{}", &[&names.join("\n")]), NIIF_ERROR);
        }
    }
}

pub fn clear() {
    for id in 0..ACTIVE.take().len() {
        let _ = unsafe { UnregisterHotKey(main_window(), id as i32) };
    }
    HOOKED.write().unwrap().clear();
    if let Some(thread) = HOOK_THREAD.take() {
        let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

/// The hook has its own thread, so that the work of the main window does not delay typing
fn start_hook() -> bool {
    HOOK_TARGET.store(main_window().0 as isize, Relaxed);
    let (ready, started) = mpsc::channel();
    std::thread::spawn(move || unsafe {
        let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), instance(), 0) else {
            let _ = ready.send(None);
            return;
        };
        let mut msg = MSG::default();
        // creates the message queue before the main thread learns the id
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let _ = ready.send(Some(GetCurrentThreadId()));
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {}
        let _ = UnhookWindowsHookEx(hook);
    });
    let thread = started.recv().ok().flatten();
    HOOK_THREAD.set(thread);
    thread.is_some()
}

/// Modifiers held down now
pub fn held_mods() -> u32 {
    let held = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(key.0 as i32) } < 0;
    let mut mods = 0;
    for (on, bit) in [
        (held(VK_MENU), ALT),
        (held(VK_CONTROL), CTRL),
        (held(VK_SHIFT), SHIFT),
        (held(VK_LWIN) || held(VK_RWIN), WIN),
    ] {
        if on {
            mods |= bit;
        }
    }
    mods
}

/// A press of an “empty” key. Without it, releasing Alt or Win opens the window menu or Start,
/// because Windows has not seen the key that the hook swallowed
pub fn send_mask_key() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: MASK_KEY, dwFlags: flags, ..Default::default() },
        },
    };
    let keys = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
}

/// A combination of modifiers alone works when they are released and no other key was pressed
/// in between: this way Win + Alt does not get in the way of Win + Alt + R
#[derive(Default)]
struct Chord {
    seen: u32,
    spoiled: bool,
}

impl Chord {
    /// `bit` — the modifier, or 0 for an ordinary key; `held` — what was held before the event.
    /// Returns the released combination
    fn on_key(&mut self, bit: u32, up: bool, held: u32) -> Option<u32> {
        match (bit, up) {
            (0, false) => self.spoiled = true,
            (0, true) => {}
            (_, false) => {
                if held == 0 {
                    *self = Chord::default();
                }
                self.seen |= bit;
            }
            (_, true) if held & !bit == 0 => {
                let clean = !std::mem::replace(&mut self.spoiled, true);
                return clean.then_some(self.seen);
            }
            (_, true) => {}
        }
        None
    }
}

fn modifier(key: u32) -> u32 {
    match VIRTUAL_KEY(key as u16) {
        VK_LMENU | VK_RMENU | VK_MENU => ALT,
        VK_LCONTROL | VK_RCONTROL | VK_CONTROL => CTRL,
        VK_LSHIFT | VK_RSHIFT | VK_SHIFT => SHIFT,
        VK_LWIN | VK_RWIN => WIN,
        _ => 0,
    }
}

fn watch_chord(key: u32, up: bool) {
    thread_local!(static CHORD: RefCell<Chord> = RefCell::new(Chord::default()));
    let (bit, held) = (modifier(key), held_mods());
    let (released, seen) = CHORD.with_borrow_mut(|chord| {
        let released = chord.on_key(bit, up, held);
        (released, if chord.spoiled { 0 } else { chord.seen })
    });
    if !up && held & bit == 0 && hooked_id(MODS_ONLY, seen).is_some() {
        send_mask_key(); // while they are held: otherwise the release opens Start or the window menu
    }
    if let Some(id) = released.and_then(|mods| hooked_id(MODS_ONLY, mods)) {
        post_hotkey(id);
    }
}

fn post_hotkey(id: usize) {
    let target = HWND(HOOK_TARGET.load(Relaxed) as *mut c_void);
    let _ = unsafe { PostMessageW(target, WM_HOOK_HOTKEY, WPARAM(id), LPARAM(0)) };
}

unsafe extern "system" fn hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let event = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        if event.vkCode != MASK_KEY.0 as u32 {
            watch_chord(event.vkCode, event.flags.contains(LLKHF_UP));
        }
        let swallowed = &SWALLOWED[event.vkCode as usize & 0xFF];
        if event.flags.contains(LLKHF_UP) {
            if swallowed.swap(false, Relaxed) {
                return LRESULT(1);
            }
        } else if swallowed.load(Relaxed) {
            return LRESULT(1); // auto-repeat of a held key
        } else if let Some(id) = hooked_id(event.vkCode, held_mods()).filter(|_| event.vkCode != MODS_ONLY) {
            swallowed.store(true, Relaxed);
            send_mask_key();
            post_hotkey(id);
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

fn hooked_id(key: u32, mods: u32) -> Option<usize> {
    let hooked = HOOKED.read().ok()?;
    let pressed = Hotkey { mods, key };
    hooked.iter().find(|(hotkey, _)| *hotkey == pressed).map(|(_, id)| *id)
}

// ---- Names for people ----

pub fn describe_mods(mods: u32) -> String {
    let names = [(WIN, "Win"), (CTRL, "Ctrl"), (SHIFT, "Shift"), (ALT, "Alt")];
    names.iter().filter(|(bit, _)| mods & bit != 0).map(|(_, name)| format!("{name} + ")).collect()
}

pub fn describe(hotkey: Hotkey) -> String {
    if hotkey.key == MODS_ONLY {
        return describe_mods(hotkey.mods).trim_end_matches(" + ").to_string();
    }
    describe_mods(hotkey.mods) + &key_name(hotkey.key)
}

fn key_name(key: u32) -> String {
    match VIRTUAL_KEY(key as u16) {
        VK_LEFT => "←".into(),
        VK_RIGHT => "→".into(),
        VK_UP => "↑".into(),
        VK_DOWN => "↓".into(),
        VK_SPACE => tr("Space").into(),
        VK_PRIOR => "Page Up".into(),
        VK_NEXT => "Page Down".into(),
        VK_HOME => "Home".into(),
        VK_END => "End".into(),
        VK_INSERT => "Insert".into(),
        VK_DELETE => "Delete".into(),
        VK_PAUSE => "Pause".into(),
        _ => unsafe {
            let scan = MapVirtualKeyW(key, MAPVK_VK_TO_VSC_EX);
            let extended = if scan & 0xFF00 != 0 { 1 << 24 } else { 0 };
            let mut name = [0u16; 64];
            match GetKeyNameTextW(((scan & 0xFF) << 16 | extended) as i32, &mut name) {
                0 => fill("key {}", &[&key]),
                len => String::from_utf16_lossy(&name[..len as usize]),
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT;

    #[test]
    fn default_bindings() {
        let list = bindings(&DEFAULT);
        assert_eq!(list.len(), 28);
        assert!(list.contains(&(Hotkey { mods: ALT, key: '1' as u32 }, Action::Switch(0))));
        assert!(list.contains(&(Hotkey { mods: CTRL | ALT, key: '9' as u32 }, Action::Move(8))));
        assert!(list.contains(&(Hotkey { mods: SHIFT | ALT, key: '5' as u32 }, Action::Follow(4))));
        assert!(!has_conflict(&DEFAULT));
    }

    #[test]
    fn finds_conflicts() {
        let same_mods = Config { move_mods: ALT, ..DEFAULT };
        assert!(has_conflict(&same_mods));
        let with = |keys: &[(Action, Hotkey)]| {
            let mut config = DEFAULT;
            keys.iter().for_each(|(action, hotkey)| config.keys[key_index(*action)] = *hotkey);
            config
        };
        assert!(has_conflict(&with(&[(Action::Pin, Hotkey { mods: ALT, key: '3' as u32 })])));
        let arrow = Hotkey { mods: CTRL | ALT, key: VK_LEFT.0 as u32 };
        assert!(!has_conflict(&with(&[(Action::Left, arrow)])));
        assert!(has_conflict(&with(&[(Action::Left, arrow), (Action::ShiftRight, arrow)])));
    }

    #[test]
    fn describes_hotkeys() {
        assert_eq!(describe(Hotkey { mods: CTRL | ALT, key: VK_LEFT.0 as u32 }), "Ctrl + Alt + ←");
        assert_eq!(describe(Hotkey { mods: WIN | ALT, key: MODS_ONLY }), "Win + Alt");
    }

    /// Keys in a row: a positive number — press, a negative one — release, 0 — an ordinary key
    fn released(keys: &[i32]) -> Vec<u32> {
        let (mut chord, mut held) = (Chord::default(), 0);
        let mut fired = Vec::new();
        for &key in keys {
            let bit = key.unsigned_abs();
            fired.extend(chord.on_key(bit, key < 0, held));
            held = if key < 0 { held & !bit } else { held | bit };
        }
        fired
    }

    #[test]
    fn chords_of_modifiers_only() {
        let (win, alt, ctrl) = (WIN as i32, ALT as i32, CTRL as i32);
        assert_eq!(released(&[win, alt, -alt, -win]), [WIN | ALT]);
        assert_eq!(released(&[alt, win, win, win, -alt, -win]), [WIN | ALT]);
        assert_eq!(released(&[win, alt, 0, -alt, -win]), []);
        assert_eq!(released(&[win, alt, 0, -win, -alt, win, alt, -win, -alt]), [WIN | ALT]);
        assert_eq!(released(&[win, alt, ctrl, -ctrl, -alt, -win]), [WIN | ALT | CTRL]);
        assert_eq!(released(&[win, -win, alt, -alt]), [WIN, ALT]);
    }
}
