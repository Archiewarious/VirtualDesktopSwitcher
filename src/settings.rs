//! Окно настроек. Изменения применяются и сохраняются сразу.
//!
//! Каждый переключатель и поле — отдельное дочернее окно: работают Tab, стрелки и пробел,
//! а экранная лупа видит, где фокус.
use crate::config::{self, Config, Hotkey, ThemeChoice, DEFAULT};
use crate::hotkeys::{self, ALT, CTRL, SHIFT, WIN};
use crate::paint::{mix, paint_window, rect, Canvas, Font, Theme};
use crate::win::{create_window, register_class};
use crate::{autostart, desktops, install, overlay, APP_NAME};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---- Что показывает окно ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Item {
    Switch,
    Move,
    Follow,
    Show,
    Autostart,
    Previous,
    Left,
    Right,
    Pin,
    Size,
    Create,
    Theme,
    More,
    Reset,
}

const ITEMS: [Item; 14] = [
    Item::Switch,
    Item::Move,
    Item::Follow,
    Item::Show,
    Item::Autostart,
    Item::Previous,
    Item::Left,
    Item::Right,
    Item::Pin,
    Item::Size,
    Item::Create,
    Item::Theme,
    Item::More,
    Item::Reset,
];

struct Row {
    item: Item,
    title: &'static str,
    hint: &'static str,
}

const fn row(item: Item, title: &'static str, hint: &'static str) -> Row {
    Row { item, title, hint }
}

/// Главное — сразу, редкое — за кнопкой «Ещё настройки». Название стола, время показа
/// и номер на значке меняются только в settings.ini
const PAGES: [&[Row]; 2] = [
    &[
        row(Item::Switch, "Перейти на стол", ""),
        row(Item::Move, "Отправить окно на стол", "Цифра текущего стола вернёт окно"),
        row(Item::Follow, "Перейти вместе с окном", ""),
        row(Item::Show, "Номер стола на экране", ""),
        row(Item::Autostart, "Запускать вместе с Windows", ""),
    ],
    &[
        row(Item::Previous, "Предыдущий стол", ""),
        row(Item::Left, "Стол слева", ""),
        row(Item::Right, "Стол справа", ""),
        row(Item::Pin, "Окно на всех столах", ""),
        row(Item::Size, "Размер номера", ""),
        row(Item::Create, "Создавать недостающие столы", ""),
        row(Item::Theme, "Оформление", ""),
    ],
];

enum Kind {
    Toggle,
    Choice(&'static [(&'static str, u32)]),
    Keys,
    Button,
}

fn kind(item: Item) -> Kind {
    match item {
        Item::Show => Kind::Choice(&[("Нет", 0), ("В центре", 1), ("У курсора", 2)]),
        Item::Size => Kind::Choice(&[("Обычный", 100), ("Крупный", 150), ("Огромный", 200)]),
        Item::Theme => Kind::Choice(&[("Авто", 0), ("Тёмное", 1), ("Светлое", 2)]),
        Item::Autostart | Item::Create => Kind::Toggle,
        Item::More | Item::Reset => Kind::Button,
        _ => Kind::Keys,
    }
}

/// Сочетание из настройки. У «цифровых» действий key = 0: клавиша там любая из 1–9
fn hotkey(c: &Config, item: Item) -> Hotkey {
    let digits = |mods| Hotkey { mods, key: 0 };
    match item {
        Item::Switch => digits(c.switch_mods),
        Item::Move => digits(c.move_mods),
        Item::Follow => digits(c.follow_mods),
        Item::Previous => c.previous,
        Item::Left => c.left,
        Item::Right => c.right,
        Item::Pin => c.pin,
        _ => Hotkey::default(),
    }
}

fn is_digits(item: Item) -> bool {
    matches!(item, Item::Switch | Item::Move | Item::Follow)
}

/// Записать нажатое сочетание в настройки или объяснить, почему нельзя
fn with_hotkey(mut c: Config, item: Item, pressed: Hotkey) -> Result<Config, &'static str> {
    let Hotkey { mods, key } = pressed;
    if is_digits(item) {
        if !('1' as u32..='9' as u32).contains(&key) || mods == 0 {
            return Err("Нужны Ctrl, Alt или Shift и цифра 1–9");
        }
    } else if key != 0 && mods & (CTRL | ALT | WIN) == 0 && !is_safe_alone(key) {
        return Err("Добавьте Ctrl или Alt");
    }
    match item {
        Item::Switch => c.switch_mods = mods,
        Item::Move => c.move_mods = mods,
        Item::Follow => c.follow_mods = mods,
        Item::Previous => c.previous = pressed,
        Item::Left => c.left = pressed,
        Item::Right => c.right = pressed,
        Item::Pin => c.pin = pressed,
        _ => {}
    }
    if hotkeys::has_conflict(&c) {
        return Err("Уже занято другим действием");
    }
    Ok(c)
}

/// F1–F24, мультимедийные клавиши и Pause можно назначать без модификаторов
fn is_safe_alone(key: u32) -> bool {
    (0x70..=0x87).contains(&key) || (0xA6..=0xB7).contains(&key) || key == VK_PAUSE.0 as u32
}

// ---- Состояние окна ----

struct Fonts {
    text: Font,
    strong: Font,
    hint: Font,
}

/// Пояснение под строкой: что нажать или почему не вышло
#[derive(Clone, Copy)]
struct Note {
    item: Item,
    text: &'static str,
    error: bool,
}

struct State {
    hwnd: HWND,
    scale: f32,
    page: usize,
    theme: Theme,
    fonts: Fonts,
    autostart: bool,
    note: Option<Note>,
    controls: Vec<(Item, HWND)>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// поле, которое сейчас ждёт сочетание клавиш
    static CAPTURING: Cell<Option<Item>> = const { Cell::new(None) };
    static HOVER: Cell<Option<HWND>> = const { Cell::new(None) };
    /// окном управляют с клавиатуры: рамка вокруг элемента с фокусом нужна только тогда
    static KEYBOARD: Cell<bool> = const { Cell::new(false) };
}

fn window() -> Option<HWND> {
    STATE.with_borrow(|state| state.as_ref().map(|state| state.hwnd))
}

fn fonts(scale: f32) -> Fonts {
    Fonts {
        text: Font::new("Segoe UI", 16.0 * scale, 400),
        strong: Font::new("Segoe UI Semibold", 15.0 * scale, 600),
        hint: Font::new("Segoe UI", 13.0 * scale, 400),
    }
}

/// Клавиатура в окне: Tab, Enter, Esc
pub fn is_dialog_message(msg: &MSG) -> bool {
    let Some(hwnd) = window() else { return false };
    let moves = [VK_TAB, VK_SPACE, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN];
    if msg.message == WM_KEYDOWN && moves.contains(&VIRTUAL_KEY(msg.wParam.0 as u16)) {
        KEYBOARD.set(true);
    }
    unsafe { IsDialogMessageW(hwnd, msg).as_bool() }
}

// ---- Размеры для масштаба 100% ----

const WIDTH: f32 = 580.0;
const MARGIN: f32 = 28.0;
const TOP: f32 = 14.0;
/// Высота одна для обеих страниц: окно не прыгает, а «Ещё настройки» и «Назад» — на одном месте
const ROWS_HEIGHT: f32 = 350.0;
const FOOTER: f32 = 80.0;
const HEIGHT: f32 = TOP + ROWS_HEIGHT + FOOTER;
/// Запас вокруг элемента под рамку фокуса
const RING: f32 = 3.0;

fn row_height(page: usize) -> f32 {
    ROWS_HEIGHT / PAGES[page].len() as f32
}

fn control_size(item: Item) -> (f32, f32) {
    let (w, h) = match kind(item) {
        Kind::Toggle => (46.0, 24.0),
        Kind::Choice(_) => (318.0, 36.0),
        Kind::Keys => (190.0, 36.0),
        Kind::Button => (150.0, 36.0),
    };
    (w + 2.0 * RING, h + 2.0 * RING)
}

// ---- Открыть, закрыть, обновить ----

const WINDOW_CLASS: PCWSTR = w!("VirtualDesktopSwitcherSettings");
const CONTROL_CLASS: PCWSTR = w!("VirtualDesktopSwitcherControl");
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0);

pub fn show_window() {
    if let Some(hwnd) = window() {
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    register_class(WINDOW_CLASS, Some(window_proc));
    register_class(CONTROL_CLASS, Some(control_proc));
    unsafe {
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);

        let scale = dpi as f32 / 96.0;
        let (w, h) = frame_size(scale, dpi);
        let area = info.rcWork;
        let x = area.left + (area.right - area.left - w) / 2;
        let y = area.top + (area.bottom - area.top - h) / 2;
        let title = format!("Настройки — {APP_NAME}");
        let hwnd = create_window(WINDOW_EX_STYLE(0), WINDOW_CLASS, &title, STYLE, (x, y, w, h), None, 0);
        STATE.set(Some(State {
            hwnd,
            scale,
            page: 0,
            theme: Theme::current(),
            fonts: fonts(scale),
            autostart: autostart::is_enabled(),
            note: None,
            controls: Vec::new(),
        }));
        theme_title_bar();
        build_controls();
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
        KEYBOARD.set(false);
        focus_first();
    }
}

fn frame_size(scale: f32, dpi: u32) -> (i32, i32) {
    let mut frame = RECT {
        right: (WIDTH * scale).round() as i32,
        bottom: (HEIGHT * scale).round() as i32,
        ..Default::default()
    };
    let _ = unsafe { AdjustWindowRectExForDpi(&mut frame, STYLE, false, WINDOW_EX_STYLE(0), dpi) };
    (frame.right - frame.left, frame.bottom - frame.top)
}

fn theme_title_bar() {
    STATE.with_borrow(|state| {
        if let Some(state) = state {
            let dark = BOOL::from(state.theme.dark);
            let value = &dark as *const BOOL as *const c_void;
            let _ = unsafe { DwmSetWindowAttribute(state.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, value, 4) };
        }
    });
}

/// Создать элементы текущей страницы заново
fn build_controls() {
    let Some((parent, scale, page, old)) = STATE.with_borrow_mut(|state| {
        let state = state.as_mut()?;
        Some((state.hwnd, state.scale, state.page, std::mem::take(&mut state.controls)))
    }) else {
        return;
    };
    // кнопка перехода остаётся той же, чтобы не терять фокус
    let more = old.iter().find(|(item, _)| *item == Item::More).copied();
    for (item, hwnd) in old {
        if item != Item::More {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }

    let mut places = Vec::new();
    let row_height = row_height(page);
    for (index, row) in PAGES[page].iter().enumerate() {
        let (w, h) = control_size(row.item);
        let y = TOP + row_height * index as f32 + (row_height - h) / 2.0;
        places.push((row.item, WIDTH - MARGIN + RING - w, y));
    }
    let (w, h) = control_size(Item::More);
    let y = HEIGHT - (FOOTER + h) / 2.0;
    places.push((Item::More, MARGIN - RING, y));
    if page == 1 {
        places.push((Item::Reset, WIDTH - MARGIN + RING - w, y));
    }
    let controls: Vec<(Item, HWND)> = places
        .into_iter()
        .map(|(item, x, y)| {
            let px = |value: f32| (value * scale).round() as i32;
            let (w, h) = control_size(item);
            let place = (px(x), px(y), px(w), px(h));
            if let (Item::More, Some((_, hwnd))) = (item, more) {
                // в самый низ: порядок окон — это порядок перехода по Tab
                let _ = unsafe { SetWindowPos(hwnd, HWND_BOTTOM, place.0, place.1, place.2, place.3, SWP_NOACTIVATE) };
                return (item, hwnd);
            }
            let id = ITEMS.iter().position(|known| *known == item).unwrap_or(0);
            let style = WS_CHILD | WS_VISIBLE | WS_TABSTOP;
            (item, create_window(WINDOW_EX_STYLE(0), CONTROL_CLASS, "", style, place, Some(parent), id))
        })
        .collect();
    STATE.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.controls = controls;
        }
    });
    repaint();
}

/// Перерисовать всё и обновить подписи для экранных дикторов
fn repaint() {
    let Some((hwnd, controls)) =
        STATE.with_borrow(|state| state.as_ref().map(|state| (state.hwnd, state.controls.clone())))
    else {
        return;
    };
    for (item, control) in controls {
        let _ = unsafe { SetWindowTextW(control, &HSTRING::from(spoken_name(item))) };
    }
    let _ = unsafe { RedrawWindow(hwnd, None, None, RDW_INVALIDATE | RDW_ALLCHILDREN) };
}

fn focus_first() {
    let first = STATE.with_borrow(|state| state.as_ref()?.controls.first().map(|(_, hwnd)| *hwnd));
    if let Some(hwnd) = first {
        let _ = unsafe { SetFocus(hwnd) };
    }
}

fn close_window() {
    end_capture();
    // сначала забираем состояние: DestroyWindow вызывает обработчики окон
    HOVER.set(None);
    if let Some(state) = STATE.take() {
        let _ = unsafe { DestroyWindow(state.hwnd) };
    }
}

/// Windows сменила тему или цвет
pub fn refresh() {
    let theme = Theme::current();
    let changed = STATE.with_borrow_mut(|state| match state {
        Some(state) if state.theme != theme => {
            state.theme = theme;
            true
        }
        _ => false,
    });
    if changed {
        theme_title_bar();
        repaint();
    }
}

fn set_note(note: Option<Note>) {
    STATE.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.note = note;
        }
    });
}

// ---- Значения ----

fn is_on(item: Item) -> bool {
    match item {
        Item::Create => config::get().create_missing,
        Item::Autostart => STATE.with_borrow(|state| state.as_ref().is_some_and(|state| state.autostart)),
        _ => false,
    }
}

fn chosen(item: Item) -> u32 {
    let c = config::get();
    match item {
        Item::Show if !c.overlay => 0,
        Item::Show => 1 + c.overlay_at_cursor as u32,
        Item::Size => c.overlay_size,
        Item::Theme => c.theme as u32,
        _ => 0,
    }
}

fn apply(config: Config) {
    let old = config::get();
    config::set(config);
    hotkeys::apply();
    refresh();
    let look = |c: Config| (c.overlay, c.overlay_size, c.overlay_at_cursor);
    if look(old) != look(config) {
        // сразу показать, как это выглядит
        overlay::show(desktops::known_current().unwrap_or(0));
    }
}

fn toggle(item: Item) {
    match item {
        Item::Create => {
            let c = config::get();
            apply(Config { create_missing: !c.create_missing, ..c });
        }
        Item::Autostart => {
            install::set_autostart(!is_on(Item::Autostart));
            let enabled = autostart::is_enabled();
            STATE.with_borrow_mut(|state| {
                if let Some(state) = state {
                    state.autostart = enabled;
                }
            });
        }
        _ => {}
    }
    set_note(None);
    repaint();
}

fn choose(item: Item, index: usize) {
    let Kind::Choice(options) = kind(item) else { return };
    let value = options[index.min(options.len() - 1)].1;
    if value == chosen(item) {
        return;
    }
    let mut c = config::get();
    match item {
        Item::Show => {
            c.overlay = value > 0;
            c.overlay_at_cursor = value == 2;
        }
        Item::Size => c.overlay_size = value,
        Item::Theme => {
            c.theme = [ThemeChoice::System, ThemeChoice::Dark, ThemeChoice::Light][value as usize]
        }
        _ => {}
    }
    set_note(None);
    apply(c);
    repaint();
}

fn press(item: Item) {
    if item == Item::Reset {
        apply(DEFAULT);
        set_note(Some(Note { item, text: "Готово", error: false }));
        repaint();
        return;
    }
    set_note(None);
    STATE.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.page = 1 - state.page;
        }
    });
    build_controls();
}

// ---- Ввод сочетания ----

fn start_capture(item: Item) {
    // иначе нажатое сочетание сработает, а не попадёт в поле
    hotkeys::clear();
    CAPTURING.set(Some(item));
    let text = if is_digits(item) { "Например, Ctrl + 1. Esc — отмена" } else { "Esc — отмена, Delete — убрать" };
    set_note(Some(Note { item, text, error: false }));
    repaint();
}

fn end_capture() {
    if CAPTURING.take().is_some() {
        hotkeys::apply();
        set_note(None);
        repaint();
    }
}

fn save_hotkey(item: Item, pressed: Hotkey) {
    CAPTURING.set(None);
    match with_hotkey(config::get(), item, pressed) {
        Ok(config) => {
            config::set(config);
            set_note(None);
        }
        Err(text) => set_note(Some(Note { item, text, error: true })),
    }
    hotkeys::apply();
    repaint();
}

/// Модификаторы на момент обрабатываемого нажатия
fn pressed_mods() -> u32 {
    let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0 as i32) } < 0;
    let keys = [(VK_MENU, ALT), (VK_CONTROL, CTRL), (VK_SHIFT, SHIFT), (VK_LWIN, WIN), (VK_RWIN, WIN)];
    keys.into_iter().filter(|(key, _)| down(*key)).fold(0, |mods, (_, bit)| mods | bit)
}

fn capture_key(hwnd: HWND, item: Item, key: VIRTUAL_KEY) {
    let mods = pressed_mods();
    match key {
        VK_MENU | VK_CONTROL | VK_SHIFT | VK_LWIN | VK_RWIN => {
            let _ = unsafe { InvalidateRect(hwnd, None, false) };
        }
        VK_ESCAPE if mods == 0 => end_capture(),
        VK_DELETE | VK_BACK if mods == 0 && !is_digits(item) => save_hotkey(item, Hotkey::default()),
        _ => save_hotkey(item, Hotkey { mods, key: key.0 as u32 }),
    }
}

// ---- Элементы ----

fn activate(item: Item) {
    match kind(item) {
        Kind::Toggle => toggle(item),
        Kind::Keys => start_capture(item),
        Kind::Button => press(item),
        Kind::Choice(_) => {}
    }
}

fn click(hwnd: HWND, item: Item, x: i32) {
    let mut area = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut area) };
    match kind(item) {
        Kind::Choice(options) => {
            choose(item, (x.max(0) as usize * options.len()) / area.right.max(1) as usize)
        }
        // крестик справа
        Kind::Keys if can_clear(item) && x > area.right - area.bottom => save_hotkey(item, Hotkey::default()),
        _ => activate(item),
    }
}

fn can_clear(item: Item) -> bool {
    CAPTURING.get() != Some(item) && !is_digits(item) && hotkey(&config::get(), item).key != 0
}

fn step_choice(item: Item, forward: bool) {
    if let Kind::Choice(options) = kind(item) {
        let index = options.iter().position(|(_, value)| *value == chosen(item)).unwrap_or(0);
        choose(item, if forward { index + 1 } else { index.saturating_sub(1) });
    }
}

/// Надпись на кнопке с сочетанием
fn keys_text(item: Item) -> String {
    if CAPTURING.get() == Some(item) {
        return match pressed_mods() {
            0 => "Нажмите клавиши".to_string(),
            mods => hotkeys::describe_mods(mods) + "…",
        };
    }
    let hotkey = hotkey(&config::get(), item);
    if is_digits(item) {
        hotkeys::describe_mods(hotkey.mods) + "1–9"
    } else if hotkey.key != 0 {
        hotkeys::describe(hotkey)
    } else {
        "Задать".to_string()
    }
}

fn button_text(state: &State, item: Item) -> &'static str {
    match (item, state.note) {
        (Item::Reset, Some(note)) if note.item == Item::Reset => note.text,
        (Item::Reset, _) => "Сбросить всё",
        _ if state.page == 0 => "Ещё настройки",
        _ => "Назад",
    }
}

fn spoken_name(item: Item) -> String {
    let value = match kind(item) {
        Kind::Toggle => if is_on(item) { "включено" } else { "выключено" }.to_string(),
        Kind::Choice(options) => {
            options.iter().find(|(_, v)| *v == chosen(item)).map_or("", |(name, _)| name).to_string()
        }
        Kind::Keys => keys_text(item),
        Kind::Button => {
            return STATE.with_borrow(|state| state.as_ref().map_or("", |state| button_text(state, item))).to_string()
        }
    };
    let row = PAGES.iter().flat_map(|page| page.iter()).find(|row| row.item == item);
    format!("{}: {value}", row.map_or("", |row| row.title))
}

// ---- Рисование ----

const LEFT: DRAW_TEXT_FORMAT = DRAW_TEXT_FORMAT(DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0);
const CENTER: DRAW_TEXT_FORMAT = DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0);

fn draw_window(canvas: &mut Canvas, state: &State) {
    let (t, s) = (state.theme, state.scale);
    let place = |x: f32, y: f32, w: f32, h: f32| rect(x * s, y * s, w * s, h * s);
    canvas.fill(t.background);
    let height = row_height(state.page);
    for (index, row) in PAGES[state.page].iter().enumerate() {
        let y = TOP + height * index as f32;
        if index > 0 {
            let line = rect(MARGIN * s, (y * s).round(), (WIDTH - 2.0 * MARGIN) * s, s.round().max(1.0));
            canvas.round_rect(line, 0.0, t.border);
        }
        let w = WIDTH - 2.0 * MARGIN - control_size(row.item).0;
        let (hint, color) = match state.note {
            Some(note) if note.item == row.item => (note.text, if note.error { t.error } else { t.accent }),
            _ => (row.hint, t.dim),
        };
        if hint.is_empty() {
            canvas.text(row.title, place(MARGIN, y, w, height), &state.fonts.text, t.text, LEFT);
        } else {
            let middle = y + height / 2.0;
            canvas.text(row.title, place(MARGIN, middle - 22.0, w, 24.0), &state.fonts.text, t.text, LEFT);
            canvas.text(hint, place(MARGIN, middle + 1.0, w, 19.0), &state.fonts.hint, color, LEFT);
        }
    }
}

fn draw_control(canvas: &mut Canvas, state: &State, item: Item, hover: bool, focused: bool) {
    let (t, s) = (state.theme, state.scale);
    canvas.fill(t.background);
    let full = rect(0.0, 0.0, canvas.w as f32, canvas.h as f32);
    let body = full.inset(RING * s);
    let light_up = |color| if hover { mix(color, t.text, 0.08) } else { color };
    let mut radius = 6.0 * s;
    match kind(item) {
        Kind::Toggle => {
            radius = body.h / 2.0;
            let size = body.h - 9.0 * s;
            let knob = |center: f32| rect(center - size / 2.0, body.y + (body.h - size) / 2.0, size, size);
            if is_toggle_on(state, item) {
                canvas.round_rect(body, radius, light_up(t.accent));
                canvas.round_rect(knob(body.x + body.w - radius), size, t.on_accent);
            } else {
                canvas.round_rect(body, radius, light_up(t.control));
                canvas.round_frame(body, radius, 1.5 * s, t.dim);
                canvas.round_rect(knob(body.x + radius), size, t.dim);
            }
        }
        Kind::Choice(options) => {
            canvas.round_rect(body, radius, t.control);
            let width = body.w / options.len() as f32;
            for (index, (name, value)) in options.iter().enumerate() {
                let cell = rect(body.x + width * index as f32, body.y, width, body.h);
                let active = *value == chosen(item);
                if active {
                    canvas.round_rect(cell, radius, light_up(t.accent));
                }
                let color = if active { t.on_accent } else { t.text };
                canvas.text(name, cell, &state.fonts.strong, color, CENTER);
            }
        }
        Kind::Keys => {
            canvas.round_rect(body, radius, light_up(t.control));
            if CAPTURING.get() == Some(item) {
                canvas.round_frame(body, radius, 2.0 * s, t.accent);
            }
            let empty = CAPTURING.get() != Some(item) && !is_digits(item) && !can_clear(item);
            let font = if empty { &state.fonts.text } else { &state.fonts.strong };
            canvas.text(&keys_text(item), body, font, t.text, CENTER);
            if can_clear(item) {
                let area = rect(full.w - full.h, 0.0, full.h, full.h);
                canvas.text("✕", area, &state.fonts.hint, t.dim, CENTER);
            }
        }
        Kind::Button => {
            canvas.round_rect(body, radius, light_up(t.control));
            canvas.text(button_text(state, item), body, &state.fonts.strong, t.text, CENTER);
        }
    }
    if focused && KEYBOARD.get() && CAPTURING.get() != Some(item) {
        canvas.round_frame(full, radius + RING * s, 1.5 * s, t.text);
    }
}

/// Без обращения к STATE: во время рисования оно уже занято
fn is_toggle_on(state: &State, item: Item) -> bool {
    if item == Item::Autostart { state.autostart } else { is_on(item) }
}

// ---- Обработчики окон ----

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_window(hwnd, |canvas| {
                STATE.with_borrow(|state| {
                    if let Some(state) = state {
                        draw_window(canvas, state);
                    }
                })
            });
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_COMMAND => match MESSAGEBOX_RESULT((wp.0 & 0xFFFF) as i32) {
            IDCANCEL => close_window(),
            // Enter нажимает элемент с фокусом
            IDOK => {
                if let Some(item) = item_of(GetFocus()) {
                    activate(item);
                }
            }
            _ => {}
        },
        WM_DPICHANGED => {
            let area = *(lp.0 as *const RECT);
            let scale = (wp.0 & 0xFFFF) as f32 / 96.0;
            STATE.with_borrow_mut(|state| {
                if let Some(state) = state {
                    state.scale = scale;
                    state.fonts = fonts(scale);
                }
            });
            let (w, h) = (area.right - area.left, area.bottom - area.top);
            let _ = SetWindowPos(hwnd, None, area.left, area.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            build_controls();
        }
        WM_CLOSE => close_window(),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

fn item_of(hwnd: HWND) -> Option<Item> {
    STATE.with_borrow(|state| {
        let controls = &state.as_ref()?.controls;
        controls.iter().find(|(_, known)| *known == hwnd).map(|(item, _)| *item)
    })
}

unsafe extern "system" fn control_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(item) = ITEMS.get(GetDlgCtrlID(hwnd) as usize).copied() else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    let capturing = CAPTURING.get() == Some(item);
    match msg {
        WM_PAINT => {
            let (hover, focused) = (HOVER.get() == Some(hwnd), GetFocus() == hwnd);
            paint_window(hwnd, |canvas| {
                STATE.with_borrow(|state| {
                    if let Some(state) = state {
                        draw_control(canvas, state, item, hover, focused);
                    }
                })
            });
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_GETDLGCODE => {
            let code = match kind(item) {
                _ if capturing => DLGC_WANTALLKEYS,
                Kind::Choice(_) => DLGC_WANTARROWS,
                _ => return LRESULT(0),
            };
            return LRESULT(code as isize);
        }
        WM_LBUTTONDOWN => {
            KEYBOARD.set(false);
            let _ = SetFocus(hwnd);
            click(hwnd, item, (lp.0 & 0xFFFF) as i16 as i32);
        }
        WM_MOUSEMOVE => {
            if HOVER.get() != Some(hwnd) {
                HOVER.set(Some(hwnd));
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
                let _ = InvalidateRect(hwnd, None, false);
            }
        }
        WM_MOUSELEAVE => {
            HOVER.set(None);
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if capturing => capture_key(hwnd, item, VIRTUAL_KEY(wp.0 as u16)),
        WM_KEYUP | WM_SYSKEYUP if capturing => {
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_KEYDOWN => match VIRTUAL_KEY(wp.0 as u16) {
            VK_SPACE => activate(item),
            VK_LEFT | VK_UP => step_choice(item, false),
            VK_RIGHT | VK_DOWN => step_choice(item, true),
            VK_DELETE if can_clear(item) => save_hotkey(item, Hotkey::default()),
            _ => {}
        },
        // отпущенный Alt не должен открывать системное меню после ввода сочетания
        WM_SYSKEYUP | WM_SYSCHAR => {}
        WM_SETFOCUS | WM_KILLFOCUS => {
            if msg == WM_KILLFOCUS && capturing {
                end_capture();
            }
            let _ = InvalidateRect(hwnd, None, false);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digit_actions_need_digit_and_modifier() {
        let one = '1' as u32;
        let config = with_hotkey(DEFAULT, Item::Switch, Hotkey { mods: CTRL | SHIFT, key: one }).unwrap();
        assert_eq!(config.switch_mods, CTRL | SHIFT);
        assert!(with_hotkey(DEFAULT, Item::Switch, Hotkey { mods: CTRL, key: 'A' as u32 }).is_err());
        assert!(with_hotkey(DEFAULT, Item::Switch, Hotkey { mods: 0, key: one }).is_err());
        // уже занято переносом окна
        assert!(with_hotkey(DEFAULT, Item::Switch, Hotkey { mods: CTRL | ALT, key: one }).is_err());
    }

    #[test]
    fn single_keys_must_not_break_typing() {
        let try_key = |mods, key| with_hotkey(DEFAULT, Item::Pin, Hotkey { mods, key });
        assert!(try_key(0, 'A' as u32).is_err());
        assert!(try_key(SHIFT, 'A' as u32).is_err());
        assert!(try_key(CTRL | ALT, 'A' as u32).is_ok());
        assert!(try_key(0, VK_F9.0 as u32).is_ok());
        assert!(try_key(ALT, '5' as u32).is_err());
        assert_eq!(try_key(0, 0).unwrap().pin, Hotkey::default());
    }

    #[test]
    fn every_item_has_one_control() {
        let rows: Vec<Item> = PAGES.iter().flat_map(|page| page.iter()).map(|row| row.item).collect();
        assert_eq!([rows, vec![Item::More, Item::Reset]].concat(), ITEMS);
    }
}
