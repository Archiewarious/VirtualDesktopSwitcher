//! Обзор столов: сетка всех столов с живыми картинками окон на весь экран.
//!
//! Щелчок по столу или окну переходит туда, окно можно перетащить на другой стол. Крестик
//! закрывает окно или удаляет стол. Обзор плавно вырастает из рабочего стола и сжимается в него.
mod layout;
mod motion;
mod picture;

use crate::paint::{self, paint_window, rect, Canvas, Color, Font, Rect, Theme};
use crate::win::{create_window, cursor, is_program_window, process_of, register_class, screen_at, top_windows};
use crate::{desktops, overlay};
use motion::{Motion, Phase, WM_FRAME};
use picture::{bounds, relative, set_cloaked, Picture};
use std::cell::RefCell;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// Размеры для масштаба 100%
const MARGIN: f32 = 32.0;
const GAP: f32 = 24.0;
/// строка с номером, названием и крестиком над столом
const HEADER: f32 = 38.0;
const PADDING: f32 = 14.0;
/// заголовок и крестик над картинкой окна
const CAPTION: f32 = 30.0;
/// насколько надо сдвинуть мышь, чтобы щелчок стал перетаскиванием
const DRAG_START: f32 = 6.0;

/// Как крестик закрытия в самой Windows
const RED: Color = 0xC42B1C;
const WHITE: Color = 0xFFFFFF;

/// Левая кнопка нажата: бит в WM_MOUSEMOVE
const MK_LBUTTON: u32 = 1;

/// Проверять, не закрылось ли какое-нибудь окно
const TIMER_CLOSED: usize = 1;
const CHECK_MS: u32 = 100;

struct Window {
    hwnd: HWND,
    desktop: u32,
    title: String,
    /// ширина к высоте
    aspect: f32,
    picture: Picture,
    /// где окно стоит на самом столе; свёрнутое — нигде
    home: Option<Rect>,
    /// место картинки в сетке, без заголовка
    area: Rect,
    /// где картинка сейчас и откуда она туда движется
    now: Rect,
    from: Rect,
}

/// Обои или панель задач: видны, пока стол вырастает на весь экран
struct Backdrop {
    picture: Picture,
    area: Rect,
}

/// Что под курсором
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    /// номер в списке окон
    Window(usize),
    /// крестик окна
    Close(usize),
    Desktop(u32),
    /// крестик стола
    Remove(u32),
}

struct Press {
    hit: Hit,
    x: f32,
    y: f32,
    dragging: bool,
}

struct State {
    hwnd: HWND,
    /// левый верхний угол экрана
    origin: (i32, i32),
    w: i32,
    h: i32,
    scale: f32,
    theme: Theme,
    current: u32,
    /// стол, выбранный стрелками
    selected: Option<u32>,
    /// верхние — первыми
    windows: Vec<Window>,
    backdrop: Vec<Backdrop>,
    /// по одному на стол, последний — «Новый стол»
    tiles: Vec<Rect>,
    /// всё, что не меняется при движении мыши
    base: Canvas,
    hover: Option<Hit>,
    press: Option<Press>,
    motion: Option<Motion>,
    /// 0 — стол во весь экран, 1 — в сетке
    zoom: f32,
    /// что сделать, когда стол вырастет на весь экран
    after: Option<Command>,
    /// удаляется текущий стол: Windows активирует окна соседнего, но закрываться рано
    removing: bool,
}

thread_local!(static STATE: RefCell<Option<State>> = const { RefCell::new(None) });

/// Внутри нельзя спрашивать Windows о столах: пока она отвечает, к нашему окну приходят
/// сообщения, а состояние занято
fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with_borrow_mut(|state| state.as_mut().map(f))
}

// ---- Открыть и закрыть ----

pub fn toggle(current: u32) {
    if is_open() {
        execute(Command::Cancel);
    } else {
        open(current, true);
    }
}

/// Само окно обзора: его не надо запоминать и переносить, как окна программ
pub fn is_overview(hwnd: HWND) -> bool {
    STATE.with_borrow(|state| state.as_ref().is_some_and(|state| state.hwnd == hwnd))
}

fn is_open() -> bool {
    STATE.with_borrow(Option::is_some)
}

fn open(current: u32, smoothly: bool) {
    desktops::save_active_window();
    let class = w!("VirtualDesktopSwitcherOverview");
    register_class(class, Some(window_proc));
    let (screen, scale) = screen_at(cursor());
    let (w, h) = (screen.right - screen.left, screen.bottom - screen.top);
    let style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
    let hwnd = create_window(style, class, "Обзор столов", WS_POPUP, (screen.left, screen.top, w, h), None, 0);
    let origin = (screen.left, screen.top);
    // обои создаём первыми: они ниже всех окон
    let backdrop = collect_backdrop(hwnd, screen);
    STATE.set(Some(State {
        hwnd,
        origin,
        w,
        h,
        scale,
        theme: Theme::current(),
        current,
        selected: None,
        windows: collect_windows(hwnd, current, origin),
        backdrop,
        tiles: Vec::new(),
        base: Canvas::new(1, 1),
        hover: None,
        press: None,
        motion: None,
        zoom: if smoothly { 0.0 } else { 1.0 },
        after: None,
        removing: false,
    }));
    lay_out();
    with_state(|state| state.place_zoomed(current));
    unsafe {
        // картинки появились бы раньше, чем нарисуется само окно
        set_cloaked(hwnd, true);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd);
        set_cloaked(hwnd, false);
        desktops::activate(hwnd);
        SetTimer(hwnd, TIMER_CLOSED, CHECK_MS, None);
    }
    if smoothly {
        start(Phase::Open(current));
    }
}

pub fn close() {
    // сначала забираем состояние: DestroyWindow вызывает обработчик окна
    if let Some(state) = STATE.take() {
        let hwnd = state.hwnd;
        drop(state); // картинки живут не дольше окна
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

/// Окна всех столов, верхние — первыми
fn collect_windows(target: HWND, current: u32, origin: (i32, i32)) -> Vec<Window> {
    let mut list = Vec::new();
    // картинка, созданная позже, лежит выше, поэтому начинаем с нижних окон
    for hwnd in top_windows().into_iter().rev() {
        if !is_program_window(hwnd) || process_of(hwnd) == std::process::id() {
            continue;
        }
        // окна, закреплённые на всех столах, показываем на текущем
        let Some(desktop) = desktops::desktop_of(hwnd)
            .or_else(|| desktops::is_pinned(hwnd).then_some(current))
        else {
            continue;
        };
        // на своём столе окно видно, а на чужом его прячет Windows; прочие скрытые — «призраки»
        if desktop == current && desktops::is_cloaked(hwnd) {
            continue;
        }
        let Some(picture) = Picture::new(target, hwnd) else { continue };
        let mut title = [0u16; 200];
        let len = unsafe { GetWindowTextW(hwnd, &mut title) } as usize;
        let nowhere = rect(0.0, 0.0, 0.0, 0.0);
        list.push(Window {
            hwnd,
            desktop,
            title: String::from_utf16_lossy(&title[..len]),
            aspect: picture.aspect().clamp(0.4, 4.0),
            picture,
            home: home_of(hwnd, origin),
            area: nowhere,
            now: nowhere,
            from: nowhere,
        });
    }
    list.reverse();
    list
}

fn home_of(hwnd: HWND, origin: (i32, i32)) -> Option<Rect> {
    let minimized = unsafe { IsIconic(hwnd) }.as_bool();
    (!minimized).then(|| relative(bounds(hwnd), origin))
}

fn collect_backdrop(target: HWND, screen: RECT) -> Vec<Backdrop> {
    let classes = [w!("Progman"), w!("Shell_TrayWnd")];
    let windows = classes.into_iter().filter_map(|class| unsafe { FindWindowW(class, None) }.ok());
    let show = |hwnd| {
        let all = bounds(hwnd);
        // обои общие на все мониторы, нужна часть на этом
        let mut part = RECT::default();
        if !unsafe { IntersectRect(&mut part, &all, &screen) }.as_bool() {
            return None;
        }
        let picture = Picture::new(target, hwnd)?;
        picture.crop(RECT {
            left: part.left - all.left,
            top: part.top - all.top,
            right: part.right - all.left,
            bottom: part.bottom - all.top,
        });
        Some(Backdrop { picture, area: relative(part, (screen.left, screen.top)) })
    };
    windows.filter_map(show).collect()
}

// ---- Расположение ----

/// Разложить столы и окна заново и перерисовать подложку
fn lay_out() {
    let names: Vec<Option<String>> = (0..desktops::count()).map(desktops::name).collect();
    with_state(|state| state.lay_out(&names));
}

/// То же, но окна доедут до новых мест плавно
fn rearrange() {
    lay_out();
    let point = cursor();
    with_state(|state| {
        // под неподвижной мышью теперь другое окно
        state.hover = state.hit((point.x - state.origin.0) as f32, (point.y - state.origin.1) as f32);
    });
    start(Phase::Move);
}

impl State {
    fn lay_out(&mut self, names: &[Option<String>]) {
        let s = self.scale;
        let count = names.len() as u32;
        self.tiles =
            layout::grid(count as usize + 1, self.w as f32, self.h as f32, MARGIN * s, GAP * s, HEADER * s);
        for n in 0..count {
            let room = self.desk(n).inset(PADDING * s);
            let on_desktop = || self.windows.iter().enumerate().filter(|(_, window)| window.desktop == n);
            let aspects: Vec<f32> = on_desktop().map(|(_, window)| window.aspect).collect();
            let indexes: Vec<usize> = on_desktop().map(|(index, _)| index).collect();
            let places = layout::pack(&aspects, room, PADDING * s, CAPTION * s);
            for (index, area) in indexes.into_iter().zip(places) {
                self.windows[index].area = area;
            }
        }
        self.draw_base(names);
        self.repaint();
    }

    /// Прямоугольник стола без строки с номером
    fn desk(&self, n: u32) -> Rect {
        let tile = self.tiles[n as usize];
        let header = HEADER * self.scale;
        rect(tile.x, tile.y + header, tile.w, tile.h - header)
    }

    fn is_desktop(&self, n: u32) -> bool {
        (n as usize) + 1 < self.tiles.len()
    }

    /// Крестик стола: справа над ним. У единственного стола его нет
    fn remove_button(&self, n: u32) -> Option<Rect> {
        let (tile, size) = (self.tiles[n as usize], CAPTION * self.scale);
        let can_remove = self.is_desktop(n) && self.tiles.len() > 2;
        can_remove.then(|| rect(tile.x + tile.w - size, tile.y + (HEADER * self.scale - size) / 2.0, size, size))
    }

    /// Крестик окна: справа над картинкой
    fn close_button(&self, index: usize) -> Rect {
        let (area, size) = (self.windows[index].area, CAPTION * self.scale);
        rect(area.x + area.w - size, area.y - size, size, size)
    }

    fn tile_at(&self, x: f32, y: f32) -> Option<u32> {
        self.tiles.iter().position(|tile| tile.contains(x, y)).map(|n| n as u32)
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let caption = CAPTION * self.scale;
        let over = |window: &Window| {
            let Rect { x: left, y: top, w, h } = window.area;
            rect(left, top - caption, w, h + caption).contains(x, y)
        };
        if let Some(index) = self.windows.iter().position(over) {
            let close = self.close_button(index).contains(x, y);
            return Some(if close { Hit::Close(index) } else { Hit::Window(index) });
        }
        let n = self.tile_at(x, y)?;
        let remove = self.remove_button(n).is_some_and(|button| button.contains(x, y));
        Some(if remove { Hit::Remove(n) } else { Hit::Desktop(n) })
    }

    fn repaint(&self) {
        let _ = unsafe { InvalidateRect(self.hwnd, None, false) };
    }

    fn dragged(&self) -> Option<usize> {
        match &self.press {
            Some(Press { hit: Hit::Window(index), dragging: true, .. }) => Some(*index),
            _ => None,
        }
    }
}

// ---- Движение ----

fn start(phase: Phase) {
    with_state(|state| {
        for window in &mut state.windows {
            window.from = window.now;
        }
        state.motion = Some(Motion::new(state.hwnd, phase));
    });
    on_frame();
}

fn on_frame() {
    if let Some(command) = with_state(State::on_frame).flatten() {
        finish(command);
    }
}

fn between(from: Rect, to: Rect, t: f32) -> Rect {
    let mix = |a: f32, b: f32| a + (b - a) * t;
    rect(mix(from.x, to.x), mix(from.y, to.y), mix(from.w, to.w), mix(from.h, to.h))
}

impl State {
    /// Действие — когда стол вырос на весь экран и пора закрывать обзор
    fn on_frame(&mut self) -> Option<Command> {
        let motion = self.motion.as_ref()?;
        let (phase, t) = (motion.phase, motion.progress());
        match phase {
            Phase::Open(n) => {
                self.zoom = t;
                self.place_zoomed(n);
            }
            Phase::Leave(n) => {
                self.zoom = 1.0 - t;
                self.place_zoomed(n);
            }
            Phase::Move => {
                self.zoom = 1.0;
                let dragged = self.dragged();
                for (index, window) in self.windows.iter_mut().enumerate() {
                    if dragged != Some(index) {
                        window.now = between(window.from, window.area, t);
                        window.picture.place(window.now, 1.0);
                    }
                }
                self.backdrop.iter().for_each(|backdrop| backdrop.picture.place(backdrop.area, 0.0));
            }
        }
        if t < 1.0 {
            return None;
        }
        self.motion = None;
        self.repaint();
        self.after.take()
    }

    /// Стол `n` на пути между сеткой и всем экраном. Остальные столы тем временем гаснут
    fn place_zoomed(&mut self, n: u32) {
        let (desk, zoom) = (self.desk(n), self.zoom);
        let shrink = desk.w / self.w as f32;
        for Backdrop { picture, area } in &self.backdrop {
            let small = rect(desk.x + area.x * shrink, desk.y + area.y * shrink, area.w * shrink, area.h * shrink);
            picture.place(between(*area, small, zoom), 1.0 - zoom);
        }
        for window in &mut self.windows {
            let home = window.home.filter(|_| window.desktop == n);
            window.now = home.map_or(window.area, |home| between(home, window.area, zoom));
            window.picture.place(window.now, if home.is_some() { 1.0 } else { zoom });
        }
    }

    fn is_leaving(&self) -> bool {
        self.after.is_some()
    }

    /// Картинки стола `n` ложатся друг на друга так же, как сами окна; `top` — выше всех
    fn stack_as_on_screen(&mut self, n: u32, order: &[HWND], top: Option<HWND>) {
        for hwnd in order.iter().rev().filter(|hwnd| Some(**hwnd) != top).chain(&top) {
            if let Some(window) = self.windows.iter_mut().find(|window| window.hwnd == *hwnd) {
                if window.desktop == n {
                    window.home = home_of(window.hwnd, self.origin);
                    window.picture.raise();
                }
            }
        }
    }
}

// ---- Рисование ----

const CENTER: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0);
const LEFT: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0);

impl State {
    fn draw_base(&mut self, names: &[Option<String>]) {
        let count = names.len() as u32;
        let (t, s) = (self.theme, self.scale);
        let strong = Font::new("Segoe UI Semibold", 20.0 * s, 600);
        let small = Font::new("Segoe UI", 14.0 * s, 400);
        let mut canvas = Canvas::new(self.w, self.h);
        canvas.fill(t.background);
        for n in 0..=count {
            let (tile, desk) = (self.tiles[n as usize], self.desk(n));
            if n == count {
                let plus = Font::new("Segoe UI", 72.0 * s, 400);
                canvas.round_frame(desk, 10.0 * s, 2.0 * s, t.control);
                canvas.text("+", rect(desk.x, desk.y, desk.w, desk.h * 0.86), &plus, t.dim, CENTER);
                canvas.text("Новый стол", rect(desk.x, desk.y + desk.h * 0.62, desk.w, 30.0 * s), &strong, t.dim, CENTER);
                continue;
            }
            let name = names[n as usize].as_ref().map_or(String::new(), |name| format!(" — {name}"));
            let color = if n == self.current { t.accent } else { t.text };
            let header = rect(tile.x + 4.0 * s, tile.y, tile.w - (CAPTION + 12.0) * s, HEADER * s - 4.0 * s);
            canvas.text(&format!("{}{name}", n + 1), header, &strong, color, LEFT);
            canvas.round_rect(desk, 10.0 * s, paint::mix(t.background, t.control, 0.6));
        }
        for window in &self.windows {
            let Rect { x, y, w, .. } = window.area;
            // посередине и не под крестиком, пока хватает места
            let caption = CAPTION * s;
            let side = if w > 5.0 * caption { caption } else { 0.0 };
            canvas.text(&window.title, rect(x + side, y - caption, w - 2.0 * side, caption), &small, t.text, CENTER);
        }
        self.base = canvas;
    }

    /// Рамки и крестики, которые меняются вслед за мышью и стрелками
    fn draw_frames(&self, canvas: &mut Canvas) {
        let (t, s) = (self.theme, self.scale);
        let mut frame = |area: Rect, radius: f32, width: f32, color: Color| {
            canvas.round_frame(area.inset(-width), radius + width, width, color);
        };
        if self.is_desktop(self.current) {
            frame(self.desk(self.current), 10.0 * s, 2.0 * s, t.accent);
        }
        if let Some(n) = self.selected {
            frame(self.desk(n), 10.0 * s, 4.0 * s, t.text);
        }
        let dragging = self.dragged().is_some();
        let (window, desktop) = match self.hover {
            Some(Hit::Window(index) | Hit::Close(index)) => (Some(index), Some(self.windows[index].desktop)),
            Some(Hit::Desktop(n) | Hit::Remove(n)) => (None, Some(n)),
            None => (None, None),
        };
        match (window, desktop) {
            (Some(index), _) if !dragging => frame(self.windows[index].area, 0.0, 4.0 * s, t.accent),
            (_, Some(n)) => frame(self.desk(n), 10.0 * s, 4.0 * s, t.accent),
            _ => {}
        }
        if dragging {
            return;
        }
        let font = Font::new("Segoe UI", 16.0 * s, 400);
        let mut cross = |area: Rect, active: bool| {
            let (back, color) = if active { (RED, WHITE) } else { (t.control, t.text) };
            canvas.round_rect(area, 5.0 * s, back);
            canvas.text("✕", area, &font, color, CENTER);
        };
        if let Some(index) = window {
            cross(self.close_button(index), self.hover == Some(Hit::Close(index)));
        }
        if let Some((n, button)) = desktop.and_then(|n| Some((n, self.remove_button(n)?))) {
            cross(button, self.hover == Some(Hit::Remove(n)));
        }
    }
}

// ---- Мышь и клавиатура ----

/// Что делать, когда состояние уже не занято: действия открывают и закрывают окна
enum Command {
    Nothing,
    /// закрыть обзор, ничего не меняя
    Cancel,
    Go(u32),
    GoToWindow(HWND, u32),
    Drop(usize, u32),
    Close(HWND),
    Remove(u32),
}

impl State {
    fn on_press(&mut self, x: f32, y: f32) {
        self.press = self.hit(x, y).map(|hit| Press { hit, x, y, dragging: false });
    }

    fn on_move(&mut self, x: f32, y: f32) {
        let limit = DRAG_START * self.scale;
        if let Some(press) = &mut self.press {
            if let (Hit::Window(index), false) = (press.hit, press.dragging) {
                if (x - press.x).abs().max((y - press.y).abs()) >= limit {
                    press.dragging = true;
                    self.windows[index].picture.raise();
                    self.repaint();
                }
            }
        }
        let mut hover = self.hit(x, y);
        if let (Some(index), Some(press)) = (self.dragged(), &self.press) {
            let window = &mut self.windows[index];
            let Rect { x: left, y: top, w, h } = window.area;
            window.now = rect(left + x - press.x, top + y - press.y, w, h);
            window.picture.place(window.now, 1.0);
            // под окном важен только стол, куда оно попадёт
            hover = self.tile_at(x, y).map(Hit::Desktop);
        }
        if hover != self.hover {
            self.hover = hover;
            self.repaint();
        }
    }

    fn on_release(&mut self, x: f32, y: f32) -> Command {
        let released = self.hit(x, y);
        let Some(press) = self.press.take() else { return Command::Nothing };
        match press.hit {
            Hit::Window(index) if press.dragging => {
                self.hover = released;
                match self.tile_at(x, y) {
                    Some(n) if n != self.windows[index].desktop => Command::Drop(index, n),
                    _ => Command::Drop(index, self.windows[index].desktop),
                }
            }
            hit if released != Some(hit) => Command::Nothing,
            Hit::Window(index) => Command::GoToWindow(self.windows[index].hwnd, self.windows[index].desktop),
            Hit::Close(index) => Command::Close(self.windows[index].hwnd),
            Hit::Desktop(n) => Command::Go(n),
            Hit::Remove(n) => Command::Remove(n),
        }
    }

    /// Колёсико закрывает окно, как вкладку в браузере
    fn on_middle(&mut self, x: f32, y: f32) -> Command {
        match self.hit(x, y) {
            Some(Hit::Window(index) | Hit::Close(index)) => Command::Close(self.windows[index].hwnd),
            _ => Command::Nothing,
        }
    }

    fn on_key(&mut self, key: VIRTUAL_KEY) -> Command {
        let count = self.tiles.len() as i32;
        let cols = self.tiles.iter().take_while(|tile| tile.y == self.tiles[0].y).count() as i32;
        let from = self.selected.unwrap_or(self.current);
        let step = match key {
            VK_LEFT => -1,
            VK_RIGHT => 1,
            VK_UP => -cols,
            VK_DOWN => cols,
            VK_RETURN | VK_SPACE => return Command::Go(from),
            VK_ESCAPE => return Command::Cancel,
            VK_DELETE => return self.selected.map_or(Command::Nothing, Command::Remove),
            VIRTUAL_KEY(digit @ 0x31..=0x39) if (digit as i32) - 0x31 < count - 1 => {
                return Command::Go(digit as u32 - 0x31)
            }
            _ => return Command::Nothing,
        };
        let to = from as i32 + step;
        if (0..count).contains(&to) {
            self.selected = Some(to as u32);
            self.repaint();
        }
        Command::Nothing
    }

    /// Убрать из списка закрывшиеся окна
    fn forget_closed(&mut self) -> bool {
        if self.dragged().is_some() || self.is_leaving() {
            return false;
        }
        let before = self.windows.len();
        self.windows.retain(|window| unsafe { IsWindowVisible(window.hwnd) }.as_bool());
        let changed = self.windows.len() != before;
        if changed {
            // номера окон сдвинулись
            self.press = None;
            self.hover = None;
        }
        changed
    }
}

fn execute(command: Command) {
    if with_state(|state| state.is_leaving()).unwrap_or(true) {
        return;
    }
    match command {
        Command::Nothing => {}
        Command::Cancel => {
            if let Some(n) = with_state(|state| state.current) {
                leave(n, None, command);
            }
        }
        Command::Go(n) if with_state(|state| state.is_desktop(n)) == Some(true) => leave(n, None, command),
        Command::Go(_) => finish(command),
        Command::GoToWindow(hwnd, n) => leave(n, Some(hwnd), command),
        Command::Drop(index, n) => {
            let window = with_state(|state| (state.windows[index].hwnd, state.windows[index].desktop));
            let Some((hwnd, from)) = window else { return };
            if n != from && desktops::move_to(hwnd, n) {
                with_state(|state| {
                    // на новом столе окно встаёт первым
                    let mut window = state.windows.remove(index);
                    window.desktop = n;
                    state.windows.insert(0, window);
                    state.hover = None;
                });
            }
            rearrange();
        }
        Command::Close(hwnd) => {
            // программа может спросить, сохранить ли файл, поэтому ждём, пока окно исчезнет само
            if unsafe { PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_err() {
                overlay::show_message(desktops::REFUSED);
            }
        }
        Command::Remove(n) => remove(n),
    }
}

/// Плавно вырастить стол `n` на весь экран и закрыть обзор
fn leave(n: u32, top: Option<HWND>, command: Command) {
    let order = top_windows();
    with_state(|state| {
        state.stack_as_on_screen(n, &order, top);
        (state.hover, state.selected, state.press) = (None, None, None);
        state.after = Some(command);
        state.repaint();
    });
    start(Phase::Leave(n));
}

fn finish(command: Command) {
    match command {
        // сначала переход: обзор исчезнет вместе со старым столом, без мелькания
        Command::Go(n) if n < desktops::count() => desktops::go_to(n),
        Command::Go(_) => desktops::run(crate::hotkeys::Action::Create),
        Command::GoToWindow(hwnd, n) => desktops::go_to_window(hwnd, n),
        _ => {
            close();
            desktops::restore_active_window();
        }
    }
    close();
}

fn remove(n: u32) {
    let was_current = desktops::known_current() == Some(n);
    with_state(|state| state.removing = was_current);
    let removed = desktops::remove_at(n);
    let Some(hwnd) = with_state(|state| {
        state.removing = false;
        state.hwnd
    }) else {
        return;
    };
    if !removed {
        return;
    }
    if was_current {
        if desktops::is_cloaked(hwnd) {
            // обзор остался на удалённом столе
            close();
            open(desktops::known_current().unwrap_or(0), false);
            return;
        }
        desktops::activate(hwnd);
    }
    let windows = with_state(|state| state.windows.iter().map(|window| window.hwnd).collect::<Vec<_>>());
    let places: Vec<Option<u32>> = windows.unwrap_or_default().into_iter().map(desktops::desktop_of).collect();
    let current = desktops::known_current();
    with_state(|state| {
        for (window, place) in state.windows.iter_mut().zip(places) {
            window.desktop = place.unwrap_or(window.desktop.min(current.unwrap_or(0)));
        }
        state.current = current.unwrap_or(0);
        (state.hover, state.selected, state.press) = (None, None, None);
    });
    rearrange();
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let point = || ((lp.0 & 0xFFFF) as i16 as f32, (lp.0 >> 16 & 0xFFFF) as i16 as f32);
    match msg {
        WM_FRAME => on_frame(),
        WM_PAINT => paint_window(hwnd, |canvas| {
            STATE.with_borrow(|state| {
                if let Some(state) = state {
                    canvas.copy_from(&state.base);
                    state.draw_frames(canvas);
                }
            })
        }),
        WM_ERASEBKGND => return LRESULT(1),
        WM_LBUTTONDOWN => {
            let (x, y) = point();
            with_state(|state| state.on_press(x, y));
            SetCapture(hwnd);
        }
        WM_MOUSEMOVE => {
            let (x, y) = point();
            let lost = wp.0 as u32 & MK_LBUTTON == 0;
            if lost {
                cancel_drag(); // кнопку отпустили там, где мы этого не видели
            }
            with_state(|state| {
                if !state.is_leaving() {
                    state.on_move(x, y);
                }
            });
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut track);
        }
        WM_MOUSELEAVE => {
            with_state(|state| {
                if state.hover.take().is_some() {
                    state.repaint();
                }
            });
        }
        WM_LBUTTONUP => {
            let (x, y) = point();
            let command = with_state(|state| state.on_release(x, y));
            let _ = ReleaseCapture();
            execute(command.unwrap_or(Command::Nothing));
        }
        WM_MBUTTONUP => {
            let (x, y) = point();
            let command = with_state(|state| state.on_middle(x, y));
            execute(command.unwrap_or(Command::Nothing));
        }
        WM_CAPTURECHANGED => cancel_drag(),
        WM_KEYDOWN => {
            let command = with_state(|state| state.on_key(VIRTUAL_KEY(wp.0 as u16)));
            execute(command.unwrap_or(Command::Nothing));
        }
        WM_TIMER => {
            if with_state(State::forget_closed) == Some(true) {
                rearrange();
            }
        }
        // ушли в другое окно
        WM_ACTIVATE if wp.0 as u32 & 0xFFFF == WA_INACTIVE => {
            if with_state(|state| state.removing) != Some(true) {
                close();
            }
        }
        WM_CLOSE => execute(Command::Cancel),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

/// Вернуть перетаскиваемое окно на место
fn cancel_drag() {
    let dragged = with_state(|state| {
        let dragged = state.dragged().is_some();
        state.press = None;
        dragged
    });
    if dragged == Some(true) {
        start(Phase::Move);
    }
}
