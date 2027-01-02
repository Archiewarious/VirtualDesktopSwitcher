//! Окно настроек. Изменения применяются и сохраняются сразу.
//!
//! Каждый переключатель и поле — отдельное дочернее окно: работают Tab, стрелки и пробел,
//! а экранная лупа видит, где фокус.
use crate::config::{self, Config, Hotkey, ThemeChoice, DEFAULT};
use crate::hotkeys::{self, key_index, Action, ALT, CTRL, MASK_KEY, MODS_ONLY, SHIFT, WIN};
use crate::menu::{self, Entry};
use crate::paint::{mix, paint_window, rect, Canvas, Color, Font, Rect, Theme};
use crate::win::{create_window, main_window, message_box, place_on_screen, register_class, use_dark_title};
use crate::{autostart, desktops, install, overlay, rules, wheel, APP_NAME};
use std::cell::{Cell, RefCell};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---- Что показывает окно ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
    Main,
    More,
    Browse,
    Edit,
    Windows,
    Programs,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Item {
    // три сочетания с цифрой
    Switch,
    Move,
    Follow,
    /// сочетание с одной клавишей
    Key(Action),
    Show,
    Size,
    Theme,
    Autostart,
    Wrap,
    Wheel,
    CreateMissing,
    Remember,
    Open(Page),
    /// правило для программы, номер в общем списке
    Rule(usize),
    NextRules,
    // кнопки внизу
    Turn,
    Reset,
    AddRule,
}

struct Row {
    item: Item,
    title: String,
    hint: String,
}

fn row(item: Item, title: &str, hint: &str) -> Row {
    Row { item, title: title.to_string(), hint: hint.to_string() }
}

/// Больше правил на экран не помещается, остальные — за кнопкой «Дальше»
const RULES_ON_PAGE: usize = 5;

/// Главное — сразу, редкое — за кнопкой «Ещё настройки». Название стола, время показа
/// и номер на значке меняются только в settings.ini
fn rows(page: Page, first_rule: usize) -> Vec<Row> {
    match page {
        Page::Main => vec![
            row(Item::Switch, "Перейти на стол", ""),
            row(Item::Move, "Отправить окно на стол", "Цифра текущего стола вернёт окно"),
            row(Item::Follow, "Перейти вместе с окном", ""),
            row(Item::Show, "Номер стола на экране", ""),
            row(Item::Autostart, "Запускать вместе с Windows", ""),
        ],
        Page::More => vec![
            row(Item::Open(Page::Browse), "Листать столы", "Обзор, предыдущий, соседние, колесо мыши"),
            row(Item::Open(Page::Edit), "Изменить столы", "Создать, назвать, сдвинуть, удалить"),
            row(Item::Open(Page::Windows), "Окна", "На соседний стол, на все столы, поверх всех"),
            row(Item::Open(Page::Programs), "Программы", "Какая на каком столе открывается"),
            row(Item::Size, "Размер номера", ""),
            row(Item::Theme, "Оформление", ""),
        ],
        Page::Browse => vec![
            row(Item::Key(Action::Overview), "Обзор столов", "Все столы и окна на одном экране"),
            row(Item::Key(Action::Previous), "Предыдущий стол", ""),
            row(Item::Key(Action::Left), "Стол слева", ""),
            row(Item::Key(Action::Right), "Стол справа", ""),
            row(Item::Wrap, "Листать по кругу", "После последнего стола — первый"),
            row(Item::Wheel, "Листать колесом мыши", "Когда курсор на панели задач"),
        ],
        Page::Edit => {
            let keys = hotkeys::describe_mods(config::get().switch_mods);
            vec![
                row(Item::Key(Action::Create), "Новый стол", ""),
                row(Item::Key(Action::Rename), "Назвать этот стол", ""),
                row(Item::Key(Action::ShiftLeft), "Сдвинуть стол влево", ""),
                row(Item::Key(Action::ShiftRight), "Сдвинуть стол вправо", ""),
                row(Item::Key(Action::Remove), "Удалить этот стол", "Окна перейдут на соседний"),
                row(Item::CreateMissing, "Создавать недостающие", &format!("{keys}7 создаст столы до седьмого")),
            ]
        }
        Page::Windows => vec![
            row(Item::Key(Action::WindowLeft), "С окном на стол слева", ""),
            row(Item::Key(Action::WindowRight), "С окном на стол справа", ""),
            row(Item::Key(Action::Pin), "Окно на всех столах", "Ещё раз — вернуть как было"),
            row(Item::Key(Action::PinApp), "Программа на всех столах", "Все её окна, и новые тоже"),
            row(Item::Key(Action::OnTop), "Окно поверх всех", "Ещё раз — вернуть как было"),
        ],
        Page::Programs => {
            let rules = config::rules();
            let fits = rules.len() <= RULES_ON_PAGE;
            let shown = if fits { RULES_ON_PAGE } else { RULES_ON_PAGE - 1 };
            let page = rules.iter().enumerate().skip(first_rule).take(shown);
            let mut list =
                vec![row(Item::Remember, "Запоминать, где стоят окна", "После перезагрузки вернутся на свои столы")];
            list.extend(page.map(|(n, rule)| row(Item::Rule(n), &rule.name, "")));
            if !fits {
                let (from, to) = (first_rule + 1, first_rule + list.len() - 1);
                list.push(row(Item::NextRules, &format!("Показаны {from}–{to} из {}", rules.len()), ""));
            }
            list
        }
    }
}

fn page_title(page: Page) -> &'static str {
    match page {
        Page::Main => "Настройки",
        Page::More => "Ещё настройки",
        Page::Browse => "Листать столы",
        Page::Edit => "Изменить столы",
        Page::Windows => "Окна",
        Page::Programs => "Программы",
    }
}

enum Kind {
    Toggle,
    Choice(&'static [(&'static str, u32)]),
    Keys,
    Button,
    /// вся строка — переход на другой экран
    Link,
}

fn kind(item: Item) -> Kind {
    match item {
        Item::Show => Kind::Choice(&[("Нет", 0), ("В центре", 1), ("У курсора", 2)]),
        Item::Size => Kind::Choice(&[("Обычный", 100), ("Крупный", 150), ("Огромный", 200)]),
        Item::Theme => Kind::Choice(&[("Авто", 0), ("Тёмное", 1), ("Светлое", 2)]),
        Item::Autostart | Item::CreateMissing | Item::Wrap | Item::Wheel | Item::Remember => Kind::Toggle,
        Item::Switch | Item::Move | Item::Follow | Item::Key(_) => Kind::Keys,
        Item::Open(_) => Kind::Link,
        Item::Rule(_) | Item::NextRules | Item::Turn | Item::Reset | Item::AddRule => Kind::Button,
    }
}

/// Сочетание из настройки. У «цифровых» действий key = 0: клавиша там любая из 1–9
fn hotkey(c: &Config, item: Item) -> Hotkey {
    let digits = |mods| Hotkey { mods, key: 0 };
    match item {
        Item::Switch => digits(c.switch_mods),
        Item::Move => digits(c.move_mods),
        Item::Follow => digits(c.follow_mods),
        Item::Key(action) => c.keys[key_index(action)],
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
    } else if key == MODS_ONLY {
        // Alt + Shift и Ctrl + Shift переключают язык
        if mods.count_ones() < 2 || mods & (SHIFT | WIN) == SHIFT {
            return Err("Добавьте ещё одну клавишу");
        }
    } else if key != 0 && mods & (CTRL | ALT | WIN) == 0 && !is_safe_alone(key) {
        return Err("Добавьте Ctrl или Alt");
    }
    match item {
        Item::Switch => c.switch_mods = mods,
        Item::Move => c.move_mods = mods,
        Item::Follow => c.follow_mods = mods,
        Item::Key(action) => c.keys[key_index(action)] = pressed,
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
    arrow: Font,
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
    page: Page,
    first_rule: usize,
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
    /// модификаторы, зажатые во время ввода
    static CHORD: Cell<u32> = const { Cell::new(0) };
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
        arrow: Font::new("Segoe UI", 24.0 * scale, 400),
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

fn row_height(rows: usize) -> f32 {
    ROWS_HEIGHT / rows.max(5) as f32
}

/// Строка-ссылка шире остальных: подсветка выступает за текст на столько с каждой стороны
const LINK_PADDING: f32 = 12.0;

/// Вместе с запасом под рамку фокуса
fn control_size(item: Item, row_height: f32) -> (f32, f32) {
    let (w, h) = match kind(item) {
        Kind::Toggle => (46.0, 24.0),
        Kind::Choice(_) => (318.0, 36.0),
        Kind::Keys => (230.0, 36.0),
        Kind::Button => (150.0, 36.0),
        Kind::Link => return (WIDTH - 2.0 * MARGIN + 2.0 * LINK_PADDING, row_height - 4.0),
    };
    (w + 2.0 * RING, h + 2.0 * RING)
}

// ---- Открыть, закрыть, обновить ----

const WINDOW_CLASS: PCWSTR = w!("VirtualDesktopSwitcherSettings");
const CONTROL_CLASS: PCWSTR = w!("VirtualDesktopSwitcherControl");
// без кнопки «Свернуть»: окна нет на панели задач, и сворачивать его некуда
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0);

pub fn show_window() {
    match window() {
        // осталось на другом столе — открыть заново на этом
        Some(hwnd) if desktops::is_cloaked(hwnd) => close_window(),
        Some(hwnd) => {
            let _ = unsafe { SetForegroundWindow(hwnd) };
            return;
        }
        None => {}
    }
    register_class(WINDOW_CLASS, Some(window_proc));
    register_class(CONTROL_CLASS, Some(control_proc));
    unsafe {
        let (place, scale) = place_on_screen(WIDTH, HEIGHT, STYLE);
        let hwnd = create_window(WINDOW_EX_STYLE(0), WINDOW_CLASS, "", STYLE, place, Some(main_window()), 0);
        STATE.set(Some(State {
            hwnd,
            scale,
            page: Page::Main,
            first_rule: 0,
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

fn theme_title_bar() {
    STATE.with_borrow(|state| {
        if let Some(state) = state {
            use_dark_title(state.hwnd, state.theme.dark);
        }
    });
}

/// Номер левой нижней кнопки; у строк номера идут с нуля
const TURN_ID: usize = 100;

/// Создать элементы текущей страницы заново
fn build_controls() {
    let Some((parent, scale, page, first_rule, old)) = STATE.with_borrow_mut(|state| {
        let state = state.as_mut()?;
        Some((state.hwnd, state.scale, state.page, state.first_rule, std::mem::take(&mut state.controls)))
    }) else {
        return;
    };
    let title = format!("{} — {APP_NAME}", page_title(page));
    let _ = unsafe { SetWindowTextW(parent, &HSTRING::from(title)) };
    // кнопка перехода остаётся той же, чтобы не терять фокус
    let turn = old.iter().find(|(item, _)| *item == Item::Turn).copied();
    for (item, hwnd) in old {
        if item != Item::Turn {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }

    let mut places = Vec::new();
    let rows = rows(page, first_rule);
    let height = row_height(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let (w, h) = control_size(row.item, height);
        let y = TOP + height * index as f32 + (height - h) / 2.0;
        let sticks_out = if let Kind::Link = kind(row.item) { LINK_PADDING } else { RING };
        places.push((row.item, index, WIDTH - MARGIN + sticks_out - w, y));
    }
    let (w, h) = control_size(Item::Turn, height);
    let y = HEIGHT - (FOOTER + h) / 2.0;
    places.push((Item::Turn, TURN_ID, MARGIN - RING, y));
    let second = match page {
        Page::More => Some(Item::Reset),
        Page::Programs => Some(Item::AddRule),
        _ => None,
    };
    places.extend(second.map(|item| (item, TURN_ID + 1, WIDTH - MARGIN + RING - w, y)));
    let controls: Vec<(Item, HWND)> = places
        .into_iter()
        .map(|(item, id, x, y)| {
            let px = |value: f32| (value * scale).round() as i32;
            let (w, h) = control_size(item, height);
            let place = (px(x), px(y), px(w), px(h));
            if let (Item::Turn, Some((_, hwnd))) = (item, turn) {
                // в самый низ: порядок окон — это порядок перехода по Tab
                let _ = unsafe { SetWindowPos(hwnd, HWND_BOTTOM, place.0, place.1, place.2, place.3, SWP_NOACTIVATE) };
                return (item, hwnd);
            }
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
        Item::CreateMissing => config::get().create_missing,
        Item::Wrap => config::get().wrap,
        Item::Wheel => config::get().wheel,
        Item::Remember => config::get().remember,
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
    wheel::apply();
    rules::apply();
    refresh();
    let look = |c: Config| (c.overlay, c.overlay_size, c.overlay_at_cursor);
    if look(old) != look(config) {
        // сразу показать, как это выглядит
        overlay::show(desktops::known_current().unwrap_or(0));
    }
}

fn toggle(item: Item) {
    match item {
        Item::CreateMissing | Item::Wrap | Item::Wheel | Item::Remember => {
            let mut c = config::get();
            match item {
                Item::CreateMissing => c.create_missing ^= true,
                Item::Wrap => c.wrap ^= true,
                Item::Wheel => c.wheel ^= true,
                _ => c.remember ^= true,
            }
            apply(c);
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

fn press(hwnd: HWND, item: Item) {
    match item {
        Item::Open(page) => open_page(page),
        Item::Turn => {
            let page = STATE.with_borrow(|state| state.as_ref().map(|state| state.page));
            open_page(match page {
                Some(Page::Main) => Page::More,
                Some(Page::More) | None => Page::Main,
                _ => Page::More,
            });
        }
        Item::Reset => reset(),
        Item::Rule(index) => edit_rule(hwnd, index),
        Item::AddRule => add_rule(hwnd),
        Item::NextRules => {
            let count = config::rules().len();
            STATE.with_borrow_mut(|state| {
                if let Some(state) = state {
                    state.first_rule += RULES_ON_PAGE - 1;
                    if state.first_rule >= count {
                        state.first_rule = 0;
                    }
                }
            });
            build_controls();
        }
        _ => {}
    }
}

fn open_page(page: Page) {
    set_note(None);
    STATE.with_borrow_mut(|state| {
        if let Some(state) = state {
            state.page = page;
            state.first_rule = 0;
        }
    });
    build_controls();
    // строка, по которой пришли, исчезла вместе с фокусом
    if item_of(unsafe { GetFocus() }).is_none() {
        focus_first();
    }
}

fn reset() {
    let question = "Вернуть все настройки к начальным?\nПравила для программ тоже удалятся.";
    if message_box(question, APP_NAME, MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) != IDYES {
        return;
    }
    config::set_rules(Vec::new());
    apply(DEFAULT);
    set_note(Some(Note { item: Item::Reset, text: "Готово", error: false }));
    repaint();
}

// ---- Правила для программ ----

fn menu_below(button: HWND, entries: &[Entry]) -> usize {
    let mut area = RECT::default();
    let _ = unsafe { GetWindowRect(button, &mut area) };
    let Some(owner) = window() else { return 0 };
    menu::choose(owner, entries, 0, POINT { x: area.left, y: area.bottom })
}

fn edit_rule(button: HWND, index: usize) {
    const REMOVE: usize = 1000;
    let mut list = config::rules();
    let Some(rule) = list.get_mut(index) else { return };
    let count = desktops::count().max(rule.desktop + 1);
    let mut entries: Vec<Entry> =
        (0..count).map(|n| Entry::Item(n as usize + 1, format!("Стол {}", n + 1), n == rule.desktop)).collect();
    entries.extend([Entry::Line, Entry::Item(REMOVE, "Убрать из списка".to_string(), false)]);
    match menu_below(button, &entries) {
        0 => return,
        REMOVE => {
            list.remove(index);
        }
        number => rule.desktop = number as u32 - 1,
    }
    save_rules(list);
}

fn add_rule(button: HWND) {
    let mut list = config::rules();
    let mut open = rules::open_programs();
    open.retain(|program| !list.iter().any(|rule| rule.exe.eq_ignore_ascii_case(&program.exe)));
    if open.is_empty() {
        overlay::show_message("Сначала откройте программу");
        return;
    }
    let entries: Vec<Entry> =
        open.iter().enumerate().map(|(n, rule)| Entry::Item(n + 1, rule.name.clone(), false)).collect();
    let chosen = menu_below(button, &entries);
    if chosen > 0 {
        list.push(open.swap_remove(chosen - 1));
        save_rules(list);
    }
}

fn save_rules(list: Vec<config::Rule>) {
    config::set_rules(list);
    rules::apply();
    show_rules();
}

/// Правило появилось или изменилось без участия этого окна
pub fn on_rules_changed() {
    if STATE.with_borrow(|state| state.as_ref().is_some_and(|state| state.page == Page::Programs)) {
        show_rules();
    }
}

fn show_rules() {
    let count = config::rules().len();
    STATE.with_borrow_mut(|state| {
        if let Some(state) = state {
            if count <= RULES_ON_PAGE || state.first_rule >= count {
                state.first_rule = 0;
            }
        }
    });
    build_controls();
}

// ---- Ввод сочетания ----

fn start_capture(item: Item) {
    // иначе нажатое сочетание сработает, а не попадёт в поле
    hotkeys::clear();
    CAPTURING.set(Some(item));
    CHORD.set(0);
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
            if CHORD.replace(mods) != mods && mods.count_ones() > 1 {
                hotkeys::send_mask_key(); // иначе отпускание откроет «Пуск»
            }
            let _ = unsafe { InvalidateRect(hwnd, None, false) };
        }
        MASK_KEY => {} // послали сами
        VK_ESCAPE if mods == 0 => end_capture(),
        VK_DELETE | VK_BACK if mods == 0 && !is_digits(item) => save_hotkey(item, Hotkey::default()),
        _ => save_hotkey(item, Hotkey { mods, key: key.0 as u32 }),
    }
}

/// Отпустили модификаторы, не нажав больше ничего: сочетание из них одних, как Win + Alt
fn release_key(hwnd: HWND, item: Item) {
    let mods = CHORD.take();
    if mods.count_ones() > 1 && !is_digits(item) {
        save_hotkey(item, Hotkey { mods, key: MODS_ONLY });
    }
    let _ = unsafe { InvalidateRect(hwnd, None, false) };
}

// ---- Элементы ----

fn activate(hwnd: HWND, item: Item) {
    match kind(item) {
        Kind::Toggle => toggle(item),
        Kind::Keys => start_capture(item),
        Kind::Button | Kind::Link => press(hwnd, item),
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
        _ => activate(hwnd, item),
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

fn button_text(state: &State, item: Item) -> String {
    let text = match (item, state.note) {
        (Item::Rule(index), _) => {
            return config::rules().get(index).map_or(String::new(), |rule| format!("Стол {}  ▾", rule.desktop + 1))
        }
        (Item::Reset, Some(note)) if note.item == Item::Reset => note.text,
        (Item::Reset, _) => "Сбросить всё",
        (Item::AddRule, _) => "Добавить",
        (Item::NextRules, _) => "Дальше",
        _ if state.page == Page::Main => "Ещё настройки",
        _ => "Назад",
    };
    text.to_string()
}

fn spoken_name(item: Item) -> String {
    STATE.with_borrow(|state| {
        let Some(state) = state else { return String::new() };
        let value = match kind(item) {
            Kind::Toggle => if is_toggle_on(state, item) { "включено" } else { "выключено" }.to_string(),
            Kind::Choice(options) => {
                options.iter().find(|(_, v)| *v == chosen(item)).map_or("", |(name, _)| name).to_string()
            }
            Kind::Keys => keys_text(item),
            Kind::Button => button_text(state, item),
            Kind::Link => String::new(),
        };
        let rows = rows(state.page, state.first_rule);
        match rows.iter().find(|row| row.item == item) {
            Some(row) if value.is_empty() => row.title.clone(),
            Some(row) => format!("{}: {value}", row.title),
            None => value,
        }
    })
}

// ---- Рисование ----

const LEFT: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0);
const CENTER: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0);

fn draw_window(canvas: &mut Canvas, state: &State) {
    let (t, s) = (state.theme, state.scale);
    let place = |x: f32, y: f32, w: f32, h: f32| rect(x * s, y * s, w * s, h * s);
    canvas.fill(t.background);
    let rows = rows(state.page, state.first_rule);
    let height = row_height(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let y = TOP + height * index as f32;
        if index > 0 {
            let line = rect(MARGIN * s, (y * s).round(), (WIDTH - 2.0 * MARGIN) * s, s.round().max(1.0));
            canvas.round_rect(line, 0.0, t.border);
        }
        if let Kind::Link = kind(row.item) {
            continue; // рисует себя сама
        }
        let w = WIDTH - 2.0 * MARGIN - control_size(row.item, height).0;
        let (hint, color) = match state.note {
            Some(note) if note.item == row.item => (note.text, if note.error { t.error } else { t.accent }),
            _ => (row.hint.as_str(), t.dim),
        };
        draw_title(canvas, state, place(MARGIN, y, w, height), &row.title, hint, color);
    }
    if state.page == Page::Programs && rows.len() == 1 {
        let lines = ["Программа может всегда открываться на своём столе.", "Перетащите её окно в обзоре столов или нажмите «Добавить»."];
        for (index, line) in lines.iter().enumerate() {
            let area = place(MARGIN, TOP + 130.0 + 28.0 * index as f32, WIDTH - 2.0 * MARGIN, 28.0);
            canvas.text(line, area, &state.fonts.text, t.dim, CENTER);
        }
    }
}

/// Название строки и пояснение под ним
fn draw_title(canvas: &mut Canvas, state: &State, area: Rect, title: &str, hint: &str, hint_color: Color) {
    let (t, s) = (state.theme, state.scale);
    let Rect { x, y, w, h } = area;
    if hint.is_empty() {
        canvas.text(title, area, &state.fonts.text, t.text, LEFT);
    } else {
        let middle = y + h / 2.0;
        canvas.text(title, rect(x, middle - 22.0 * s, w, 24.0 * s), &state.fonts.text, t.text, LEFT);
        canvas.text(hint, rect(x, middle + 1.0 * s, w, 19.0 * s), &state.fonts.hint, hint_color, LEFT);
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
            let cross = if can_clear(item) { full.h } else { 0.0 };
            // с крестиком текст остаётся посередине, пока помещается
            let text = keys_text(item);
            let fits = canvas.text_width(&text, font) + 2.0 * cross <= body.w;
            let area = if fits { body } else { rect(body.x + 6.0 * s, body.y, full.w - cross - 6.0 * s, body.h) };
            canvas.text(&text, area, font, t.text, CENTER);
            if cross > 0.0 {
                let area = rect(full.w - full.h, 0.0, full.h, full.h);
                canvas.text("✕", area, &state.fonts.hint, t.dim, CENTER);
            }
        }
        Kind::Button => {
            canvas.round_rect(body, radius, light_up(t.control));
            canvas.text(&button_text(state, item), body, &state.fonts.strong, t.text, CENTER);
        }
        Kind::Link => {
            let body = full.inset(RING * s);
            if hover {
                canvas.round_rect(body, radius, t.control);
            }
            let rows = rows(state.page, state.first_rule);
            if let Some(row) = rows.iter().find(|row| row.item == item) {
                let padding = LINK_PADDING * s;
                let area = rect(padding, 0.0, full.w - 4.0 * padding, full.h);
                draw_title(canvas, state, area, &row.title, &row.hint, t.dim);
            }
            let arrow = rect(full.w - 36.0 * s, -2.0 * s, 24.0 * s, full.h);
            canvas.text("›", arrow, &state.fonts.arrow, t.dim, CENTER);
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
                let focused = GetFocus();
                if let Some(item) = item_of(focused) {
                    activate(focused, item);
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
    let Some(item) = item_of(hwnd) else {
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
            if [VK_MENU, VK_CONTROL, VK_SHIFT, VK_LWIN, VK_RWIN].contains(&VIRTUAL_KEY(wp.0 as u16)) {
                release_key(hwnd, item);
            }
        }
        WM_KEYDOWN => match VIRTUAL_KEY(wp.0 as u16) {
            VK_SPACE => activate(hwnd, item),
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
        let try_key = |mods, key| with_hotkey(DEFAULT, Item::Key(Action::Pin), Hotkey { mods, key });
        assert!(try_key(0, 'A' as u32).is_err());
        assert!(try_key(SHIFT, 'A' as u32).is_err());
        assert!(try_key(CTRL | ALT, 'A' as u32).is_ok());
        assert!(try_key(0, VK_F9.0 as u32).is_ok());
        assert!(try_key(ALT, '5' as u32).is_err());
        assert_eq!(try_key(0, 0).unwrap(), DEFAULT);
        assert!(try_key(WIN | ALT, MODS_ONLY).is_ok());
        assert!(try_key(ALT | SHIFT, MODS_ONLY).is_err());
        assert!(try_key(WIN, MODS_ONLY).is_err());
    }

    #[test]
    fn every_action_has_one_row() {
        let pages = [Page::Main, Page::More, Page::Browse, Page::Edit, Page::Windows];
        let items: Vec<Item> = pages.iter().flat_map(|page| rows(*page, 0)).map(|row| row.item).collect();
        for (action, name) in hotkeys::SINGLE {
            let shown = items.iter().filter(|item| **item == Item::Key(action)).count();
            assert_eq!(shown, 1, "{name}");
        }
        assert!(pages.iter().all(|page| (5..=6).contains(&rows(*page, 0).len())));
    }
}
