//! Регистрация горячих клавиш.
//!
//! Обычный путь — RegisterHotKey. Если сочетание уже занято другой программой,
//! оно перехватывается клавиатурным хуком (так же делал AutoHotkey). Сочетания из одних
//! модификаторов, например Win + Alt, RegisterHotKey не умеет, их тоже ловит хук.
use crate::config::{self, Config, Hotkey};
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
/// Вместо кода клавиши: сочетание из одних модификаторов
pub const MODS_ONLY: u32 = 0xFF;
/// Код, которого нет на клавиатурах
pub const MASK_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// Номера столов — с нуля
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Switch(u32),
    Move(u32),
    Follow(u32),
    /// сетка всех столов
    Overview,
    Previous,
    Left,
    Right,
    /// перейти на соседний стол вместе с окном
    WindowLeft,
    WindowRight,
    Pin,
    PinApp,
    OnTop,
    Create,
    Remove,
    Rename,
    /// поменять стол местами с соседним
    ShiftLeft,
    ShiftRight,
}

/// Действия с одной клавишей и их имена в settings.ini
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

/// Место действия в списке SINGLE и в Config::keys
pub fn key_index(action: Action) -> usize {
    SINGLE.iter().position(|(known, _)| *known == action).expect("действие с одной клавишей")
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

/// Сочетания, которые сработали бы на два действия сразу
pub fn has_conflict(c: &Config) -> bool {
    let list = bindings(c);
    list.iter().enumerate().any(|(i, (hotkey, _))| list[..i].iter().any(|(other, _)| other == hotkey))
}

thread_local! {
    /// id хоткея = номер в этом списке
    static ACTIVE: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
    static PAUSED: Cell<bool> = const { Cell::new(false) };
    /// поток клавиатурного хука, если он запущен
    static HOOK_THREAD: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Сочетания для хука и их id
static HOOKED: RwLock<Vec<(Hotkey, usize)>> = RwLock::new(Vec::new());
/// Проглоченные нажатия: их отпускание тоже не должно дойти до окон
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

/// Зарегистрировать хоткеи заново по текущим настройкам
pub fn apply() {
    clear();
    if is_paused() {
        return;
    }
    let list = bindings(&config::get());
    let mut taken = Vec::new();
    for (id, (hotkey, action)) in list.iter().enumerate() {
        // удержание клавиши повторяет только шаг влево/вправо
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
            tray::notify(&format!("Не удалось назначить:\n{}", names.join("\n")), NIIF_ERROR);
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

/// Хук живёт в своём потоке, чтобы работа главного окна не задерживала ввод
fn start_hook() -> bool {
    HOOK_TARGET.store(main_window().0 as isize, Relaxed);
    let (ready, started) = mpsc::channel();
    std::thread::spawn(move || unsafe {
        let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), instance(), 0) else {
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
    let thread = started.recv().ok().flatten();
    HOOK_THREAD.set(thread);
    thread.is_some()
}

/// Зажатые сейчас модификаторы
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

/// Нажатие «пустой» клавиши: без него отпускание Alt/Win откроет меню окна или «Пуск»,
/// ведь Windows не увидела клавишу, которую проглотил хук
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

/// Сочетание из одних модификаторов срабатывает, когда их отпустили и других клавиш между
/// ними не было: так Win + Alt не мешает Win + Alt + R
#[derive(Default)]
struct Chord {
    seen: u32,
    spoiled: bool,
}

impl Chord {
    /// `bit` — модификатор или 0 для обычной клавиши, `held` — что было зажато до события.
    /// Возвращает отпущенное сочетание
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
        send_mask_key(); // пока зажаты: иначе отпускание откроет «Пуск» или меню окна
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
            return LRESULT(1); // автоповтор удерживаемой клавиши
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

// ---- Названия для человека ----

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
        VK_SPACE => "Пробел".into(),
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
                0 => format!("клавиша {key}"),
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
        assert_eq!(list.len(), 27);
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

    /// Нажатия подряд: положительное число — нажать, отрицательное — отпустить, 0 — обычная клавиша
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
