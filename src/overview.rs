//! Обзор столов: сетка всех столов с живыми картинками окон на весь экран.
//!
//! Щелчок по столу или окну переходит туда, окно можно перетащить на другой стол.
//! Картинки рисует сама Windows (DWM) поверх нашего окна, их не надо ни снимать, ни обновлять.
use crate::paint::{paint_window, rect, Canvas, Color, Font, Rect, Theme};
use crate::win::{create_window, cursor, is_program_window, process_of, register_class, screen_at, top_windows};
use crate::{desktops, paint};
use std::cell::RefCell;
use windows::core::w;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// Размеры для масштаба 100%
const MARGIN: f32 = 32.0;
const GAP: f32 = 24.0;
/// строка с номером и названием над столом
const HEADER: f32 = 38.0;
const PADDING: f32 = 14.0;
/// заголовок под картинкой окна
const CAPTION: f32 = 24.0;
/// насколько надо сдвинуть мышь, чтобы щелчок стал перетаскиванием
const DRAG_START: f32 = 6.0;

/// Левая кнопка нажата: бит в WM_MOUSEMOVE
const MK_LBUTTON: u32 = 1;

struct Window {
    hwnd: HWND,
    desktop: u32,
    title: String,
    /// ширина к высоте
    aspect: f32,
    thumbnail: isize,
    /// место картинки, без заголовка
    area: Rect,
}

/// Что под курсором
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    /// номер в списке окон
    Window(usize),
    Desktop(u32),
}

struct Press {
    hit: Hit,
    x: f32,
    y: f32,
    dragging: bool,
}

struct State {
    hwnd: HWND,
    w: i32,
    h: i32,
    scale: f32,
    theme: Theme,
    current: u32,
    /// стол, выбранный стрелками
    selected: Option<u32>,
    windows: Vec<Window>,
    /// по одному на стол, последний — «Новый стол»
    tiles: Vec<Rect>,
    /// всё, что не меняется при движении мыши
    base: Canvas,
    hover: Option<Hit>,
    press: Option<Press>,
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
        cancel();
    } else {
        open(current);
    }
}

/// Само окно обзора: его не надо запоминать и переносить, как окна программ
pub fn is_overview(hwnd: HWND) -> bool {
    STATE.with_borrow(|state| state.as_ref().is_some_and(|state| state.hwnd == hwnd))
}

fn is_open() -> bool {
    STATE.with_borrow(Option::is_some)
}

fn open(current: u32) {
    desktops::save_active_window();
    let class = w!("VirtualDesktopSwitcherOverview");
    register_class(class, Some(window_proc));
    let (screen, scale) = screen_at(cursor());
    let (w, h) = (screen.right - screen.left, screen.bottom - screen.top);
    let style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
    let hwnd = create_window(style, class, "Обзор столов", WS_POPUP, (screen.left, screen.top, w, h), None, 0);
    STATE.set(Some(State {
        hwnd,
        w,
        h,
        scale,
        theme: Theme::current(),
        current,
        selected: None,
        windows: collect_windows(hwnd, current),
        tiles: Vec::new(),
        base: Canvas::new(1, 1),
        hover: None,
        press: None,
    }));
    arrange();
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    desktops::activate(hwnd);
}

pub fn close() {
    // сначала забираем состояние: DestroyWindow вызывает обработчик окна
    if let Some(state) = STATE.take() {
        for window in &state.windows {
            let _ = unsafe { DwmUnregisterThumbnail(window.thumbnail) };
        }
        let _ = unsafe { DestroyWindow(state.hwnd) };
    }
}

/// Закрыть, ничего не меняя, и вернуть фокус прежнему окну
fn cancel() {
    close();
    desktops::restore_active_window();
}

/// Окна всех столов, недавние — первыми
fn collect_windows(target: HWND, current: u32) -> Vec<Window> {
    let mut list = Vec::new();
    for hwnd in top_windows() {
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
        let Ok(thumbnail) = (unsafe { DwmRegisterThumbnail(target, hwnd) }) else { continue };
        let size = unsafe { DwmQueryThumbnailSourceSize(thumbnail) }.unwrap_or(SIZE { cx: 16, cy: 9 });
        let aspect = (size.cx.max(1) as f32 / size.cy.max(1) as f32).clamp(0.4, 4.0);
        let mut title = [0u16; 200];
        let len = unsafe { GetWindowTextW(hwnd, &mut title) } as usize;
        let title = String::from_utf16_lossy(&title[..len]);
        list.push(Window { hwnd, desktop, title, aspect, thumbnail, area: rect(0.0, 0.0, 0.0, 0.0) });
    }
    list
}

// ---- Расположение ----

/// Места столов на экране: столько столбцов, чтобы столы вышли как можно крупнее
fn grid(count: usize, w: f32, h: f32, margin: f32, gap: f32, header: f32) -> Vec<Rect> {
    let aspect = w / h;
    let tile = |cols: usize| {
        let rows = count.div_ceil(cols);
        let room_w = (w - 2.0 * margin - gap * (cols - 1) as f32) / cols as f32;
        let room_h = (h - 2.0 * margin - gap * (rows - 1) as f32) / rows as f32 - header;
        let width = room_w.min(room_h * aspect).max(1.0);
        (width, width / aspect + header)
    };
    let cols = (1..=count).max_by(|a, b| tile(*a).0.total_cmp(&tile(*b).0)).unwrap_or(1);
    let (tw, th) = tile(cols);
    let rows = count.div_ceil(cols);
    let left = (w - tw * cols as f32 - gap * (cols - 1) as f32) / 2.0;
    let top = (h - th * rows as f32 - gap * (rows - 1) as f32) / 2.0;
    (0..count)
        .map(|n| rect(left + (tw + gap) * (n % cols) as f32, top + (th + gap) * (n / cols) as f32, tw, th))
        .collect()
}

/// Места окон внутри стола: рядами, без наложения, одинаковой высоты и как можно крупнее
fn pack(aspects: &[f32], room: Rect, gap: f32, caption: f32) -> Vec<Rect> {
    let count = aspects.len();
    if count == 0 {
        return Vec::new();
    }
    let height = |rows: usize| {
        let by_height = (room.h - gap * (rows - 1) as f32) / rows as f32 - caption;
        let by_width = aspects.chunks(count.div_ceil(rows)).map(|row| {
            (room.w - gap * (row.len() - 1) as f32) / row.iter().sum::<f32>()
        });
        by_width.fold(by_height, f32::min).max(1.0)
    };
    let rows = (1..=count).max_by(|a, b| height(*a).total_cmp(&height(*b))).unwrap_or(1);
    let h = height(rows);
    let lines: Vec<&[f32]> = aspects.chunks(count.div_ceil(rows)).collect();
    let total = (h + caption) * lines.len() as f32 + gap * (lines.len() - 1) as f32;
    let mut y = room.y + (room.h - total) / 2.0;
    let mut places = Vec::with_capacity(count);
    for line in lines {
        let width = line.iter().sum::<f32>() * h + gap * (line.len() - 1) as f32;
        let mut x = room.x + (room.w - width) / 2.0;
        for aspect in line {
            places.push(rect(x, y, aspect * h, h));
            x += aspect * h + gap;
        }
        y += h + caption + gap;
    }
    places
}

/// Разложить столы и окна заново и перерисовать подложку
fn arrange() {
    let names: Vec<Option<String>> = (0..desktops::count()).map(desktops::name).collect();
    with_state(|state| state.arrange(&names));
}

impl State {
    fn arrange(&mut self, names: &[Option<String>]) {
        let s = self.scale;
        let count = names.len() as u32;
        self.tiles =
            grid(count as usize + 1, self.w as f32, self.h as f32, MARGIN * s, GAP * s, HEADER * s);
        for n in 0..count {
            let room = self.desk(n).inset(PADDING * s);
            let on_desktop = || self.windows.iter().enumerate().filter(|(_, window)| window.desktop == n);
            let aspects: Vec<f32> = on_desktop().map(|(_, window)| window.aspect).collect();
            let indexes: Vec<usize> = on_desktop().map(|(index, _)| index).collect();
            for (index, area) in indexes.into_iter().zip(pack(&aspects, room, PADDING * s, CAPTION * s)) {
                self.windows[index].area = area;
            }
        }
        for window in &self.windows {
            place_thumbnail(window.thumbnail, window.area);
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

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let caption = CAPTION * self.scale;
        let over = |window: &Window| {
            rect(window.area.x, window.area.y, window.area.w, window.area.h + caption).contains(x, y)
        };
        let tile = || self.tiles.iter().position(|tile| tile.contains(x, y)).map(|n| Hit::Desktop(n as u32));
        self.windows.iter().position(over).map(Hit::Window).or_else(tile)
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

fn place_thumbnail(thumbnail: isize, area: Rect) {
    let px = |value: f32| value.round() as i32;
    let place = RECT {
        left: px(area.x),
        top: px(area.y),
        right: px(area.x + area.w),
        bottom: px(area.y + area.h),
    };
    let properties = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE,
        rcDestination: place,
        fVisible: BOOL::from(true),
        ..Default::default()
    };
    let _ = unsafe { DwmUpdateThumbnailProperties(thumbnail, &properties) };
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
                canvas.round_frame(desk, 10.0 * s, 2.0 * s, t.control);
                canvas.text("+", rect(desk.x, desk.y, desk.w, desk.h * 0.86), &self.plus_font(), t.dim, CENTER);
                canvas.text("Новый стол", rect(desk.x, desk.y + desk.h * 0.62, desk.w, 30.0 * s), &strong, t.dim, CENTER);
                continue;
            }
            let name = names[n as usize].as_ref().map_or(String::new(), |name| format!(" — {name}"));
            let color = if n == self.current { t.accent } else { t.text };
            let header = rect(tile.x + 4.0 * s, tile.y, tile.w - 8.0 * s, HEADER * s - 4.0 * s);
            canvas.text(&format!("{}{name}", n + 1), header, &strong, color, LEFT);
            canvas.round_rect(desk, 10.0 * s, paint::mix(t.background, t.control, 0.6));
        }
        for window in &self.windows {
            let Rect { x, y, w, h } = window.area;
            // видно, если Windows не отдала картинку
            canvas.round_rect(window.area, 0.0, t.control);
            canvas.text(&window.title, rect(x, y + h, w, CAPTION * s), &small, t.text, CENTER);
        }
        self.base = canvas;
    }

    fn plus_font(&self) -> Font {
        Font::new("Segoe UI", 72.0 * self.scale, 400)
    }

    /// Рамки, которые меняются вслед за мышью и стрелками
    fn draw_frames(&self, canvas: &mut Canvas) {
        let (t, s) = (self.theme, self.scale);
        let mut frame = |area: Rect, radius: f32, width: f32, color: Color| {
            canvas.round_frame(area.inset(-width), radius + width, width, color);
        };
        if (self.current as usize) < self.tiles.len() {
            frame(self.desk(self.current), 10.0 * s, 2.0 * s, t.accent);
        }
        if let Some(n) = self.selected {
            frame(self.desk(n), 10.0 * s, 4.0 * s, t.text);
        }
        match (self.hover, self.dragged()) {
            (Some(Hit::Desktop(n)), _) => frame(self.desk(n), 10.0 * s, 4.0 * s, t.accent),
            (Some(Hit::Window(index)), None) => frame(self.windows[index].area, 0.0, 4.0 * s, t.accent),
            _ => {}
        }
    }
}

// ---- Мышь и клавиатура ----

/// Что делать, когда состояние уже не занято: действия открывают и закрывают окна
enum Command {
    Nothing,
    Go(u32),
    GoToWindow(HWND, u32),
    Drop(usize, u32),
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
                    self.raise(index);
                    self.repaint();
                }
            }
        }
        let mut hover = self.hit(x, y);
        if let (Some(index), Some(press)) = (self.dragged(), &self.press) {
            let window = &self.windows[index];
            let Rect { x: left, y: top, w, h } = window.area;
            place_thumbnail(window.thumbnail, rect(left + x - press.x, top + y - press.y, w, h));
            // под окном важен только стол, куда оно попадёт
            hover = self.tiles.iter().position(|tile| tile.contains(x, y)).map(|n| Hit::Desktop(n as u32));
        }
        if hover != self.hover {
            self.hover = hover;
            self.repaint();
        }
    }

    /// Картинки лежат в порядке создания: чтобы эта стала верхней, её надо создать заново
    fn raise(&mut self, index: usize) {
        let window = &mut self.windows[index];
        unsafe {
            if let Ok(thumbnail) = DwmRegisterThumbnail(self.hwnd, window.hwnd) {
                let _ = DwmUnregisterThumbnail(window.thumbnail);
                window.thumbnail = thumbnail;
                place_thumbnail(thumbnail, window.area);
            }
        }
    }

    fn on_release(&mut self, x: f32, y: f32) -> Command {
        let Some(press) = self.press.take() else { return Command::Nothing };
        let released = self.hit(x, y);
        let tile = self.tiles.iter().position(|tile| tile.contains(x, y));
        match press.hit {
            Hit::Window(index) if press.dragging => match tile {
                Some(n) if n as u32 != self.windows[index].desktop => Command::Drop(index, n as u32),
                _ => {
                    self.put_back(index);
                    Command::Nothing
                }
            },
            hit if released != Some(hit) => Command::Nothing,
            Hit::Window(index) => Command::GoToWindow(self.windows[index].hwnd, self.windows[index].desktop),
            Hit::Desktop(n) => Command::Go(n),
        }
    }

    fn put_back(&mut self, index: usize) {
        place_thumbnail(self.windows[index].thumbnail, self.windows[index].area);
        self.hover = None;
        self.repaint();
    }

    fn cancel_drag(&mut self) {
        let dragged = self.dragged();
        self.press = None;
        if let Some(index) = dragged {
            self.put_back(index);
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
}

fn execute(command: Command) {
    match command {
        Command::Nothing => {}
        Command::Go(n) => {
            if n < desktops::count() {
                // сначала переход: обзор исчезнет вместе со старым столом, без мелькания
                desktops::go_to(n);
            } else {
                desktops::run(crate::hotkeys::Action::Create);
            }
            close();
        }
        Command::GoToWindow(hwnd, n) => {
            desktops::go_to_window(hwnd, n);
            close();
        }
        Command::Drop(index, n) => {
            let Some(hwnd) = with_state(|state| state.windows[index].hwnd) else { return };
            let moved = desktops::move_to(hwnd, n);
            with_state(|state| {
                if moved {
                    // на новом столе окно встаёт первым
                    let mut window = state.windows.remove(index);
                    window.desktop = n;
                    state.windows.insert(0, window);
                }
                state.hover = None;
            });
            arrange();
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let point = || ((lp.0 & 0xFFFF) as i16 as f32, (lp.0 >> 16 & 0xFFFF) as i16 as f32);
    match msg {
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
            with_state(|state| {
                if wp.0 as u32 & MK_LBUTTON == 0 && state.press.is_some() {
                    state.cancel_drag(); // кнопку отпустили там, где мы этого не видели
                }
                state.on_move(x, y)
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
        WM_CAPTURECHANGED => {
            with_state(State::cancel_drag);
        }
        WM_KEYDOWN => match VIRTUAL_KEY(wp.0 as u16) {
            VK_ESCAPE => cancel(),
            key => {
                let command = with_state(|state| state.on_key(key));
                execute(command.unwrap_or(Command::Nothing));
            }
        },
        // ушли в другое окно
        WM_ACTIVATE if wp.0 as u32 & 0xFFFF == WA_INACTIVE => close(),
        WM_CLOSE => cancel(),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inside(inner: Rect, outer: Rect) -> bool {
        inner.x >= outer.x - 0.01
            && inner.y >= outer.y - 0.01
            && inner.x + inner.w <= outer.x + outer.w + 0.01
            && inner.y + inner.h <= outer.y + outer.h + 0.01
    }

    fn overlap(a: Rect, b: Rect) -> bool {
        a.x + 0.01 < b.x + b.w && b.x + 0.01 < a.x + a.w && a.y + 0.01 < b.y + b.h && b.y + 0.01 < a.y + a.h
    }

    fn check(places: &[Rect], room: Rect) {
        for (i, place) in places.iter().enumerate() {
            assert!(inside(*place, room), "{place:?} снаружи {room:?}");
            assert!(places[..i].iter().all(|other| !overlap(*place, *other)));
        }
    }

    #[test]
    fn desktops_fit_any_screen() {
        for (w, h) in [(2560.0, 1440.0), (1366.0, 768.0), (1080.0, 1920.0), (5120.0, 1440.0)] {
            for count in 2..=21 {
                let tiles = grid(count, w, h, 32.0, 24.0, 38.0);
                assert_eq!(tiles.len(), count);
                check(&tiles, rect(0.0, 0.0, w, h));
            }
        }
        // шесть мест на широком экране — три на два
        let tiles = grid(6, 2560.0, 1440.0, 40.0, 30.0, 47.0);
        assert_eq!(tiles.iter().filter(|tile| tile.y == tiles[0].y).count(), 3);
    }

    #[test]
    fn windows_never_overlap() {
        let room = rect(100.0, 50.0, 760.0, 430.0);
        let shapes = [1.85, 0.6, 1.3, 4.0, 0.4, 1.0, 1.78];
        for count in 0..=25 {
            let aspects: Vec<f32> = (0..count).map(|n| shapes[n % shapes.len()]).collect();
            let places = pack(&aspects, room, 14.0, 24.0);
            assert_eq!(places.len(), count);
            let with_caption: Vec<Rect> = places.iter().map(|p| rect(p.x, p.y, p.w, p.h + 24.0)).collect();
            if count <= 16 {
                check(&with_caption, room);
            }
        }
    }
}
