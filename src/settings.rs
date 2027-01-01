//! Окно настроек. Изменения применяются и сохраняются сразу.
//!
//! Каждый переключатель и поле — отдельное дочернее окно: работают Tab, стрелки и пробел,
//! а экранная лупа видит, где фокус.
use crate::config::{self, Config, Hotkey, ThemeChoice, DEFAULT};
use crate::hotkeys::{self, ALT, CTRL, SHIFT, WIN};
use crate::paint::{mix, paint_window, rect, Canvas, Font, Theme};
use crate::win::{create_window, register_class};
use crate::{autostart, desktops, install, overlay, tray, APP_NAME, VERSION};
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
    Page,
    Switch,
    Move,
    Follow,
    Previous,
    Left,
    Right,
    Pin,
    Overlay,
    Name,
    Size,
    Time,
    Place,
    Autostart,
    Create,
    Number,
    Theme,
    Reset,
}

const ITEMS: [Item; 18] = [
    Item::Page,
    Item::Switch,
    Item::Move,
    Item::Follow,
    Item::Previous,
    Item::Left,
    Item::Right,
    Item::Pin,
    Item::Overlay,
    Item::Name,
    Item::Size,
    Item::Time,
    Item::Place,
    Item::Autostart,
    Item::Create,
    Item::Number,
    Item::Theme,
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

const PAGES: [&[Row]; 3] = [
    &[
        row(Item::Switch, "Перейти на стол", ""),
        row(Item::Move, "Перенести окно на стол", "Сам остаёшься на месте"),
        row(Item::Follow, "Перенести окно и перейти", ""),
        row(Item::Previous, "Предыдущий стол", "Туда и обратно одной клавишей"),
        row(Item::Left, "Стол слева", ""),
        row(Item::Right, "Стол справа", ""),
        row(Item::Pin, "Окно на всех столах", "Повторное нажатие отменяет"),
    ],
    &[
        row(Item::Overlay, "Показывать при переключении", ""),
        row(Item::Name, "Название стола", "Если столу дано имя"),
        row(Item::Size, "Размер", ""),
        row(Item::Time, "Время показа", ""),
        row(Item::Place, "Место", ""),
    ],
    &[
        row(Item::Autostart, "Запускать при входе в Windows", ""),
        row(Item::Create, "Создавать недостающие столы", "Alt + 7 создаст столы до седьмого"),
        row(Item::Number, "Номер стола на значке в трее", ""),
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
        Item::Page => Kind::Choice(&[("Клавиши", 0), ("Оверлей", 1), ("Общие", 2)]),
        Item::Size => Kind::Choice(&[("75%", 75), ("100%", 100), ("150%", 150), ("200%", 200)]),
        Item::Time => Kind::Choice(&[("0,5 с", 500), ("0,9 с", 850), ("1,5 с", 1500), ("3 с", 3000)]),
        Item::Place => Kind::Choice(&[("В центре", 0), ("У курсора", 1)]),
        Item::Theme => Kind::Choice(&[("Системное", 0), ("Тёмное", 1), ("Светлое", 2)]),
        Item::Overlay | Item::Name | Item::Autostart | Item::Create | Item::Number => Kind::Toggle,
        Item::Reset => Kind::Button,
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
            return Err("Здесь нужны Ctrl, Alt или Shift вместе с цифрой от 1 до 9.");
        }
    } else if key != 0 && mods & (CTRL | ALT | WIN) == 0 && !is_safe_alone(key) {
        return Err("Добавьте Ctrl или Alt: иначе эта клавиша перестанет печатать.");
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
        return Err("Это сочетание уже занято другим действием.");
    }
    Ok(c)
}

/// F1–F24, мультимедийные клавиши и Pause можно назначать без модификаторов
fn is_safe_alone(key: u32) -> bool {
    (0x70..=0x87).contains(&key) || (0xA6..=0xB7).contains(&key) || key == VK_PAUSE.0 as u32
}

// ---- Состояние окна ----

struct Fonts {
    title: Font,
    strong: Font,
    hint: Font,
}

struct State {
    hwnd: HWND,
    scale: f32,
    page: usize,
    theme: Theme,
    fonts: Fonts,
    autostart: bool,
    message: &'static str,
    controls: Vec<(Item, HWND)>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// поле, которое сейчас ждёт сочетание клавиш
    static CAPTURING: Cell<Option<Item>> = const { Cell::new(None) };
    static HOVER: Cell<Option<HWND>> = const { Cell::new(None) };
}

fn window() -> Option<HWND> {
    STATE.with_borrow(|state| state.as_ref().map(|state| state.hwnd))
}

fn fonts(scale: f32) -> Fonts {
    Fonts {
        title: Font::new("Segoe UI Variable Text", 15.0 * scale, 400),
        strong: Font::new("Segoe UI Variable Text", 14.0 * scale, 600),
        hint: Font::new("Segoe UI Variable Text", 13.0 * scale, 400),
    }
}

/// Клавиатура в окне: Tab, Enter, Esc
pub fn is_dialog_message(msg: &MSG) -> bool {
    window().is_some_and(|hwnd| unsafe { IsDialogMessageW(hwnd, msg).as_bool() })
}

// ---- Размеры для масштаба 100% ----

const WIDTH: f32 = 540.0;
const MARGIN: f32 = 20.0;
const TABS_HEIGHT: f32 = 36.0;
const CARD_TOP: f32 = MARGIN + TABS_HEIGHT + 16.0;
const ROW: f32 = 54.0;
const FOOTER: f32 = 62.0;
const PADDING: f32 = 16.0;

/// Высота одна для всех страниц, чтобы окно не прыгало при переходе
const HEIGHT: f32 = CARD_TOP + ROW * 7.0 + FOOTER;

fn row_top(index: usize) -> f32 {
    CARD_TOP + ROW * index as f32
}

fn control_size(item: Item) -> (f32, f32) {
    match kind(item) {
        Kind::Toggle => (52.0, 32.0),
        Kind::Choice(options) => match item {
            Item::Page => (WIDTH - 2.0 * MARGIN, TABS_HEIGHT),
            Item::Theme => (330.0, 34.0),
            _ => (options.len() as f32 * if options.len() > 2 { 68.0 } else { 104.0 }, 34.0),
        },
        Kind::Keys => (232.0, 36.0),
        Kind::Button => (170.0, 34.0),
    }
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
            message: "",
            controls: Vec::new(),
        }));
        theme_title_bar();
        build_controls();
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
        focus_item(Item::Page);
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
    let keep_tabs = old.iter().find(|(item, _)| *item == Item::Page).copied();
    for (item, hwnd) in old {
        if item != Item::Page {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }

    let mut places = vec![(Item::Page, MARGIN, MARGIN)];
    for (index, row) in PAGES[page].iter().enumerate() {
        let (w, h) = control_size(row.item);
        places.push((row.item, WIDTH - MARGIN - PADDING - w, row_top(index) + (ROW - h) / 2.0));
    }
    if page == 2 {
        let (w, h) = control_size(Item::Reset);
        places.push((Item::Reset, WIDTH - MARGIN - w, HEIGHT - (FOOTER + h) / 2.0));
    }
    let controls: Vec<(Item, HWND)> = places
        .into_iter()
        .map(|(item, x, y)| {
            let px = |value: f32| (value * scale).round() as i32;
            let (w, h) = control_size(item);
            let place = (px(x), px(y), px(w), px(h));
            if let (Item::Page, Some((_, tabs))) = (item, keep_tabs) {
                let _ = unsafe { MoveWindow(tabs, place.0, place.1, place.2, place.3, true) };
                return (item, tabs);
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

fn focus_item(item: Item) {
    let control = STATE.with_borrow(|state| {
        let controls = &state.as_ref()?.controls;
        controls.iter().find(|(known, _)| *known == item).map(|(_, hwnd)| *hwnd)
    });
    if let Some(hwnd) = control {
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

fn set_message(message: &'static str) {
    STATE.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.message = message;
        }
    });
}

// ---- Значения ----

fn is_on(item: Item) -> bool {
    let c = config::get();
    match item {
        Item::Overlay => c.overlay,
        Item::Name => c.overlay_name,
        Item::Create => c.create_missing,
        Item::Number => c.tray_number,
        Item::Autostart => STATE.with_borrow(|state| state.as_ref().is_some_and(|state| state.autostart)),
        _ => false,
    }
}

fn chosen(item: Item) -> u32 {
    let c = config::get();
    match item {
        Item::Page => STATE.with_borrow(|state| state.as_ref().map_or(0, |state| state.page as u32)),
        Item::Size => c.overlay_size,
        Item::Time => c.overlay_ms,
        Item::Place => c.overlay_at_cursor as u32,
        Item::Theme => c.theme as u32,
        _ => 0,
    }
}

fn apply(config: Config) {
    let old = config::get();
    config::set(config);
    hotkeys::apply();
    if old.tray_number != config.tray_number {
        tray::refresh_icon();
    }
    refresh();
    let overlay_changed = (old.overlay, old.overlay_name, old.overlay_size, old.overlay_ms, old.overlay_at_cursor)
        != (config.overlay, config.overlay_name, config.overlay_size, config.overlay_ms, config.overlay_at_cursor);
    if overlay_changed {
        // сразу показать, как это выглядит
        overlay::show(desktops::known_current().unwrap_or(0));
    }
}

fn toggle(item: Item) {
    let mut c = config::get();
    match item {
        Item::Overlay => c.overlay ^= true,
        Item::Name => c.overlay_name ^= true,
        Item::Create => c.create_missing ^= true,
        Item::Number => c.tray_number ^= true,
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
    if c != config::get() {
        apply(c);
    }
    set_message("");
    repaint();
}

fn choose(item: Item, index: usize) {
    let Kind::Choice(options) = kind(item) else { return };
    let value = options[index.min(options.len() - 1)].1;
    if value == chosen(item) {
        return;
    }
    set_message("");
    if item == Item::Page {
        STATE.with_borrow_mut(|state| {
            if let Some(state) = state {
                state.page = value as usize;
            }
        });
        build_controls();
        return;
    }
    let mut c = config::get();
    match item {
        Item::Size => c.overlay_size = value,
        Item::Time => c.overlay_ms = value,
        Item::Place => c.overlay_at_cursor = value == 1,
        Item::Theme => {
            c.theme = [ThemeChoice::System, ThemeChoice::Dark, ThemeChoice::Light][value as usize]
        }
        _ => {}
    }
    apply(c);
    repaint();
}

fn reset() {
    apply(DEFAULT);
    set_message("Настройки сброшены.");
    repaint();
}

// ---- Ввод сочетания ----

fn start_capture(item: Item) {
    // иначе нажатое сочетание сработает, а не попадёт в поле
    hotkeys::clear();
    CAPTURING.set(Some(item));
    set_message(if is_digits(item) {
        "Нажмите нужные клавиши вместе с любой цифрой. Esc — отмена."
    } else {
        "Нажмите сочетание. Esc — отмена, Delete — убрать."
    });
    repaint();
}

fn end_capture() {
    if CAPTURING.take().is_some() {
        hotkeys::apply();
        set_message("");
        repaint();
    }
}

fn save_hotkey(item: Item, pressed: Hotkey) {
    CAPTURING.set(None);
    match with_hotkey(config::get(), item, pressed) {
        Ok(config) => {
            config::set(config);
            set_message("");
        }
        Err(text) => set_message(text),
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
        Kind::Button => reset(),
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

/// Части сочетания — каждая рисуется отдельной клавишей
fn key_caps(item: Item) -> Vec<String> {
    if CAPTURING.get() == Some(item) {
        let mods = pressed_mods();
        return split_caps(&(hotkeys::describe_mods(mods) + "…"));
    }
    let hotkey = hotkey(&config::get(), item);
    if is_digits(item) {
        split_caps(&(hotkeys::describe_mods(hotkey.mods) + "1–9"))
    } else if hotkey.key != 0 {
        split_caps(&hotkeys::describe(hotkey))
    } else {
        Vec::new()
    }
}

fn split_caps(text: &str) -> Vec<String> {
    text.split(" + ").map(str::to_string).collect()
}

fn title_of(item: Item) -> &'static str {
    let row = PAGES.iter().flat_map(|page| page.iter()).find(|row| row.item == item);
    match item {
        Item::Page => "Раздел",
        Item::Reset => "Сбросить настройки",
        _ => row.map_or("", |row| row.title),
    }
}

fn spoken_name(item: Item) -> String {
    let value = match kind(item) {
        Kind::Toggle => if is_on(item) { "включено" } else { "выключено" }.to_string(),
        Kind::Choice(options) => {
            options.iter().find(|(_, v)| *v == chosen(item)).map_or("", |(name, _)| name).to_string()
        }
        Kind::Keys => match key_caps(item) {
            caps if caps.is_empty() => "не задано".to_string(),
            caps => caps.join(" + "),
        },
        Kind::Button => return title_of(item).to_string(),
    };
    format!("{}: {value}", title_of(item))
}

// ---- Рисование ----

const LEFT: DRAW_TEXT_FORMAT = DRAW_TEXT_FORMAT(DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0);
const CENTER: DRAW_TEXT_FORMAT = DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0);

fn draw_window(canvas: &mut Canvas, state: &State) {
    let (t, s) = (state.theme, state.scale);
    let place = |x: f32, y: f32, w: f32, h: f32| rect(x * s, y * s, w * s, h * s);
    canvas.fill(t.background);
    let rows = PAGES[state.page];
    let card = place(MARGIN, CARD_TOP, WIDTH - 2.0 * MARGIN, ROW * rows.len() as f32);
    canvas.round_rect(card, 8.0 * s, t.card);
    canvas.round_frame(card, 8.0 * s, s.max(1.0), t.border);
    for (index, row) in rows.iter().enumerate() {
        let y = row_top(index);
        if index > 0 {
            let line = rect(card.x, (y * s).round(), card.w, s.round().max(1.0));
            canvas.round_rect(line, 0.0, t.border);
        }
        let (x, w) = (MARGIN + PADDING, WIDTH - 2.0 * (MARGIN + PADDING) - control_size(row.item).0);
        if row.hint.is_empty() {
            canvas.text(row.title, place(x, y, w, ROW), &state.fonts.title, t.text, LEFT);
        } else {
            canvas.text(row.title, place(x, y + 7.0, w, 22.0), &state.fonts.title, t.text, LEFT);
            canvas.text(row.hint, place(x, y + 28.0, w, 19.0), &state.fonts.hint, t.dim, LEFT);
        }
    }
    let move_keys = hotkeys::describe_mods(config::get().move_mods);
    let recall = format!("{move_keys}номер текущего стола — вернуть последнее перенесённое окно.");
    let version = format!("Версия {VERSION}");
    let capturing = CAPTURING.get().is_some();
    let (text, color) = match state.message {
        "" if state.page == 0 => (recall.as_str(), t.dim),
        "" if state.page == 2 => (version.as_str(), t.dim),
        "" => ("", t.dim),
        message if capturing || message == "Настройки сброшены." => (message, t.accent),
        message => (message, t.error),
    };
    let right = if state.page == 2 { control_size(Item::Reset).0 + 12.0 } else { 0.0 };
    let footer = place(MARGIN + 2.0, HEIGHT - FOOTER, WIDTH - 2.0 * MARGIN - right, FOOTER);
    canvas.text(text, footer, &state.fonts.hint, color, LEFT);
}

fn draw_control(canvas: &mut Canvas, state: &State, item: Item, hover: bool, focused: bool) {
    let (t, s) = (state.theme, state.scale);
    let on_card = !matches!(item, Item::Page | Item::Reset);
    canvas.fill(if on_card { t.card } else { t.background });
    let full = rect(0.0, 0.0, canvas.w as f32, canvas.h as f32);
    let body = full.inset(2.0 * s);
    let light_up = |color| if hover { mix(color, t.text, 0.08) } else { color };
    let radius = 6.0 * s;
    let line = s.max(1.0);
    match kind(item) {
        Kind::Toggle => {
            let (w, h) = (42.0 * s, 22.0 * s);
            let pill = rect((full.w - w) / 2.0, (full.h - h) / 2.0, w, h);
            let knob_size = if hover { 15.0 * s } else { 13.0 * s };
            let knob = |center: f32| {
                rect(center - knob_size / 2.0, (full.h - knob_size) / 2.0, knob_size, knob_size)
            };
            if is_toggle_on(state, item) {
                canvas.round_rect(pill, h / 2.0, light_up(t.accent));
                canvas.round_rect(knob(pill.x + w - h / 2.0), knob_size, t.on_accent);
            } else {
                canvas.round_rect(pill, h / 2.0, light_up(t.control));
                canvas.round_frame(pill, h / 2.0, 1.5 * s, t.dim);
                canvas.round_rect(knob(pill.x + h / 2.0), knob_size, t.dim);
            }
        }
        Kind::Choice(options) => {
            canvas.round_rect(body, radius, t.control);
            let width = body.w / options.len() as f32;
            let selected = if item == Item::Page { state.page as u32 } else { chosen(item) };
            for (index, (name, value)) in options.iter().enumerate() {
                let cell = rect(body.x + width * index as f32, body.y, width, body.h);
                let active = *value == selected;
                if active {
                    canvas.round_rect(cell, radius, light_up(t.accent));
                }
                let color = if active { t.on_accent } else { t.text };
                canvas.text(name, cell, &state.fonts.strong, color, CENTER);
            }
        }
        Kind::Keys => {
            let capturing = CAPTURING.get() == Some(item);
            canvas.round_rect(body, radius, light_up(t.control));
            if capturing {
                canvas.round_frame(body, radius, 2.0 * s, t.accent);
            }
            let caps = key_caps(item);
            if caps.is_empty() {
                canvas.text("Не задано", body, &state.fonts.hint, t.dim, CENTER);
            }
            let space = 6.0 * s;
            let widths: Vec<f32> =
                caps.iter().map(|cap| canvas.text_width(cap, &state.fonts.strong) + 16.0 * s).collect();
            let cross = if can_clear(item) { full.h - 4.0 * s } else { 0.0 };
            let total = widths.iter().sum::<f32>() + space * (caps.len().max(1) - 1) as f32;
            let mut x = (full.w - cross - total) / 2.0;
            for (cap, width) in caps.iter().zip(widths) {
                let key = rect(x, body.y + 5.0 * s, width, body.h - 10.0 * s);
                canvas.round_rect(key, 4.0 * s, t.card);
                canvas.round_frame(key, 4.0 * s, line, t.border);
                canvas.text(cap, key, &state.fonts.strong, t.text, CENTER);
                x += width + space;
            }
            if cross > 0.0 {
                let area = rect(full.w - full.h, 0.0, full.h, full.h);
                canvas.text("✕", area, &state.fonts.hint, t.dim, CENTER);
            }
        }
        Kind::Button => {
            canvas.round_rect(body, radius, light_up(t.control));
            canvas.round_frame(body, radius, line, t.border);
            canvas.text(title_of(item), body, &state.fonts.title, t.text, CENTER);
        }
    }
    if focused && CAPTURING.get() != Some(item) {
        canvas.round_frame(full, radius + 2.0 * s, 1.5 * s, t.text);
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
        for page in PAGES {
            for row in page {
                assert!(ITEMS.contains(&row.item));
                assert!(!row.title.is_empty());
            }
            assert!(page.len() <= 7);
        }
    }
}
