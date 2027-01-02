//! Overview: a full-screen grid of all desktops with live pictures of their windows.
//!
//! A click on a desktop or a window goes there. Windows are dragged to other desktops, desktops
//! are dragged to other places, a click on a name edits it. Crosses close windows and remove
//! desktops. Typing looks for a window. The overview grows out of the desktop and back into it.
mod layout;
mod motion;
mod picture;
mod search;

use crate::field::Field;
use crate::lang::{fill, tr};
use crate::paint::{self, paint_window, rect, Canvas, Color, Font, Rect, Theme};
use crate::win::{create_window, cursor, is_program_window, process_of, register_class, screen_at, top_windows};
use crate::{desktops, overlay, rules};
use motion::{Motion, Phase, WM_FRAME};
use picture::{bounds, relative, set_cloaked, Picture};
use std::cell::RefCell;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// Sizes at 100% scale
const MARGIN: f32 = 32.0;
const GAP: f32 = 24.0;
/// the search box above the grid
const SEARCH: Rect = Rect { x: 0.0, y: 16.0, w: 480.0, h: 40.0 };
/// the line with the number, the name and the cross above a desktop
const HEADER: f32 = 38.0;
const PADDING: f32 = 14.0;
/// title and cross above the picture of a window
const CAPTION: f32 = 30.0;
/// how far the mouse must move to turn a click into a drag
const DRAG_START: f32 = 6.0;

/// How visible the windows are that the search did not find
const DIMMED: f32 = 0.15;

/// The same as the close button of Windows itself
const RED: Color = 0xC42B1C;
const WHITE: Color = 0xFFFFFF;

/// The left button is down: a bit in WM_MOUSEMOVE
const MK_LBUTTON: u32 = 1;

/// Check whether some window has closed
const TIMER_CLOSED: usize = 1;
const CHECK_MS: u32 = 100;

struct Window {
    hwnd: HWND,
    desktop: u32,
    title: String,
    /// the title and the program, for the search
    words: String,
    /// width to height
    aspect: f32,
    picture: Picture,
    /// where the window is on the desktop itself; a minimized one is nowhere
    home: Option<Rect>,
    /// place of the picture in the grid, without the title
    area: Rect,
    /// where the picture is now and where it is moving from
    now: Rect,
    from: Rect,
    /// 1 or less when the search did not find the window
    opacity: f32,
}

/// Wallpaper or taskbar: visible while a desktop grows to the full screen
struct Backdrop {
    picture: Picture,
    area: Rect,
}

/// What is under the pointer
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    /// number in the list of windows
    Window(usize),
    /// cross of a window
    Close(usize),
    Desktop(u32),
    /// number and name above a desktop
    Name(u32),
    /// cross of a desktop
    Remove(u32),
}

struct Press {
    hit: Hit,
    x: f32,
    y: f32,
    dragging: bool,
    /// how far the mouse has moved since then
    offset: (f32, f32),
}

/// A desktop on its way to another place
#[derive(Clone, Copy)]
struct Carried {
    /// the place it would take now
    now: u32,
    /// its number before the drag
    from: u32,
}

/// The name of a desktop is being edited
struct Editor {
    field: Field,
    desktop: u32,
}

struct State {
    hwnd: HWND,
    /// top left corner of the screen
    origin: (i32, i32),
    w: i32,
    h: i32,
    scale: f32,
    theme: Theme,
    current: u32,
    /// desktop selected with the arrow keys
    selected: Option<u32>,
    /// top ones first
    windows: Vec<Window>,
    /// names of the desktops, in their order on the screen
    names: Vec<Option<String>>,
    backdrop: Vec<Backdrop>,
    /// one for each desktop, the last is “New desktop”
    tiles: Vec<Rect>,
    /// everything that does not change when the mouse moves
    base: Canvas,
    hover: Option<Hit>,
    press: Option<Press>,
    carried: Option<Carried>,
    editor: Option<Editor>,
    /// what has been typed to find a window
    query: String,
    /// windows found by it, the best ones first
    found: Vec<HWND>,
    /// which of them Enter opens
    choice: usize,
    motion: Option<Motion>,
    /// 0 — the desktop fills the screen, 1 — it is in the grid
    zoom: f32,
    /// what to do when the desktop has grown to the full screen
    after: Option<Command>,
    /// the current desktop is being removed: Windows activates windows of the next one, too early to close
    removing: bool,
}

thread_local!(static STATE: RefCell<Option<State>> = const { RefCell::new(None) });

/// Do not ask Windows about desktops inside: while it answers, messages come to our window,
/// and the state is busy
fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with_borrow_mut(|state| state.as_mut().map(f))
}

// ---- Open and close ----

pub fn toggle(current: u32) {
    if is_open() {
        finish_rename(true);
        cancel_drag();
        execute(Command::Cancel);
    } else {
        open(current, true);
    }
}

/// The overview window itself: it must not be remembered and moved like windows of programs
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
    let place = (screen.left, screen.top, w, h);
    let hwnd = create_window(style, class, tr("Desktop overview"), WS_POPUP | WS_CLIPCHILDREN, place, None, 0);
    let origin = (screen.left, screen.top);
    // the wallpaper goes first: it is below all windows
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
        names: Vec::new(),
        backdrop,
        tiles: Vec::new(),
        base: Canvas::new(1, 1),
        hover: None,
        press: None,
        carried: None,
        editor: None,
        query: String::new(),
        found: Vec::new(),
        choice: 0,
        motion: None,
        zoom: if smoothly { 0.0 } else { 1.0 },
        after: None,
        removing: false,
    }));
    lay_out();
    with_state(|state| state.place_zoomed(current));
    unsafe {
        // the pictures would appear before the window itself is drawn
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
    // take the state first: DestroyWindow calls the window procedure
    if let Some(state) = STATE.take() {
        let hwnd = state.hwnd;
        drop(state); // pictures live no longer than the window
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

/// Windows of all desktops, top ones first
fn collect_windows(target: HWND, current: u32, origin: (i32, i32)) -> Vec<Window> {
    let mut list = Vec::new();
    // a picture created later lies higher, so start from the bottom windows
    for hwnd in top_windows().into_iter().rev() {
        if !is_program_window(hwnd) || process_of(hwnd) == std::process::id() {
            continue;
        }
        // windows that are on all desktops are shown on the current one
        let Some(desktop) = desktops::desktop_of(hwnd)
            .or_else(|| desktops::is_pinned(hwnd).then_some(current))
        else {
            continue;
        };
        // a window is visible on its own desktop and hidden by Windows on others; the rest are “ghosts”
        if desktop == current && desktops::is_cloaked(hwnd) {
            continue;
        }
        let Some(picture) = Picture::new(target, hwnd) else { continue };
        let mut title = [0u16; 200];
        let len = unsafe { GetWindowTextW(hwnd, &mut title) } as usize;
        let nowhere = rect(0.0, 0.0, 0.0, 0.0);
        let title = String::from_utf16_lossy(&title[..len]);
        let program = rules::exe_of(hwnd).unwrap_or_default();
        list.push(Window {
            hwnd,
            desktop,
            words: format!("{title} {}", program.trim_end_matches(".exe")),
            title,
            aspect: picture.aspect().clamp(0.4, 4.0),
            picture,
            home: home_of(hwnd, origin),
            area: nowhere,
            now: nowhere,
            from: nowhere,
            opacity: 1.0,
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
        // the wallpaper spans all monitors, take the part on this one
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

// ---- Layout ----

/// Place the desktops and windows again and redraw the background
fn lay_out() {
    let names = (0..desktops::count()).map(desktops::name).collect();
    with_state(|state| {
        state.names = names;
        state.arrange();
    });
}

/// The same, but the windows move to their new places smoothly
fn rearrange() {
    lay_out();
    let point = cursor();
    with_state(|state| {
        // another window is now under the mouse that did not move
        state.hover = state.hit((point.x - state.origin.0) as f32, (point.y - state.origin.1) as f32);
    });
    start(Phase::Move);
}

impl State {
    fn arrange(&mut self) {
        let s = self.scale;
        let count = self.names.len() as u32;
        let top = (SEARCH.y + SEARCH.h - GAP / 2.0) * s;
        let room = self.h as f32 - top;
        self.tiles = layout::grid(count as usize + 1, self.w as f32, room, MARGIN * s, GAP * s, HEADER * s);
        self.tiles.iter_mut().for_each(|tile| tile.y += top);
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
        self.search();
    }

    /// Mark the windows that fit the typed text, redraw the background
    fn search(&mut self) {
        let words: Vec<&str> = self.windows.iter().map(|window| window.words.as_str()).collect();
        let found = search::find(&self.query, &words);
        self.found = found.iter().map(|index| self.windows[*index].hwnd).collect();
        self.choice = self.choice.min(self.found.len().saturating_sub(1));
        for (index, window) in self.windows.iter_mut().enumerate() {
            window.opacity = if self.query.is_empty() || found.contains(&index) { 1.0 } else { DIMMED };
        }
        self.draw_base();
        self.repaint();
    }

    /// Renumber everything as if desktop `from` already was in place `to`
    fn shift(&mut self, from: u32, to: u32) {
        let new = |n| desktops::after_move(n, from, to);
        self.windows.iter_mut().for_each(|window| window.desktop = new(window.desktop));
        self.current = new(self.current);
        self.selected = self.selected.map(new);
        let name = self.names.remove(from as usize);
        self.names.insert(to as usize, name);
    }

    /// Rectangle of a desktop without the line above it
    fn desk(&self, n: u32) -> Rect {
        let tile = self.tiles[n as usize];
        let header = HEADER * self.scale;
        rect(tile.x, tile.y + header, tile.w, tile.h - header)
    }

    fn is_desktop(&self, n: u32) -> bool {
        (n as usize) + 1 < self.tiles.len()
    }

    /// Number and name above a desktop
    fn name_area(&self, n: u32) -> Rect {
        let (tile, s) = (self.tiles[n as usize], self.scale);
        rect(tile.x, tile.y, tile.w - (CAPTION + 8.0) * s, (HEADER - 4.0) * s)
    }

    /// The box where the name is edited, to the right of the number
    fn field_area(&self, n: u32) -> Rect {
        let Rect { x, y, w, h } = self.name_area(n);
        let number = if n < 9 { 30.0 } else { 42.0 } * self.scale;
        rect(x + number, y, w - number, h)
    }

    /// Cross of a desktop: above it, on the right. The only desktop has none
    fn remove_button(&self, n: u32) -> Option<Rect> {
        let (tile, size) = (self.tiles[n as usize], CAPTION * self.scale);
        let can_remove = self.is_desktop(n) && self.tiles.len() > 2;
        can_remove.then(|| rect(tile.x + tile.w - size, tile.y + (HEADER * self.scale - size) / 2.0, size, size))
    }

    /// Cross of a window: above the picture, on the right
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
        if self.remove_button(n).is_some_and(|button| button.contains(x, y)) {
            return Some(Hit::Remove(n));
        }
        let named = self.is_desktop(n) && self.name_area(n).contains(x, y);
        Some(if named { Hit::Name(n) } else { Hit::Desktop(n) })
    }

    fn repaint(&self) {
        let _ = unsafe { InvalidateRect(self.hwnd, None, false) };
    }

    /// The window found by the typed text that Enter opens
    fn chosen(&self) -> Option<&Window> {
        let hwnd = self.found.get(self.choice)?;
        self.windows.iter().find(|window| window.hwnd == *hwnd)
    }

    fn dragged(&self) -> Option<usize> {
        match &self.press {
            Some(Press { hit: Hit::Window(index), dragging: true, .. }) => Some(*index),
            _ => None,
        }
    }
}

// ---- Motion ----

fn start(phase: Phase) {
    with_state(|state| state.start(phase));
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
    fn start(&mut self, phase: Phase) {
        for window in &mut self.windows {
            window.from = window.now;
        }
        self.motion = Some(Motion::new(self.hwnd, phase));
    }

    /// Returns the action when the desktop has grown to the full screen and it is time to close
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
                let (dragged, carried) = (self.dragged(), self.carried.map(|carried| carried.now));
                for (index, window) in self.windows.iter_mut().enumerate() {
                    if dragged != Some(index) && carried != Some(window.desktop) {
                        window.now = between(window.from, window.area, t);
                        window.picture.place(window.now, window.opacity);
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

    /// Desktop `n` on its way between the grid and the full screen, while the others fade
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
            let visible = if home.is_some() { 1.0 - zoom + zoom * window.opacity } else { zoom * window.opacity };
            window.picture.place(window.now, visible);
        }
    }

    fn is_leaving(&self) -> bool {
        self.after.is_some()
    }

    /// Pictures of desktop `n` overlap the same way as the windows themselves; `top` is above all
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

// ---- Drawing ----

const CENTER: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0);
const LEFT: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0);

impl State {
    fn draw_base(&mut self) {
        let (t, s) = (self.theme, self.scale);
        let mut canvas = Canvas::new(self.w, self.h);
        canvas.fill(t.background);
        let count = self.names.len() as u32;
        for n in (0..count).filter(|n| self.carried.map(|carried| carried.now) != Some(*n)) {
            self.draw_desktop(&mut canvas, n, (0.0, 0.0));
        }
        let desk = self.desk(count);
        let strong = Font::new("Segoe UI Semibold", 20.0 * s, 600);
        let plus = Font::new("Segoe UI", 72.0 * s, 400);
        canvas.round_frame(desk, 10.0 * s, 2.0 * s, t.control);
        canvas.text("+", rect(desk.x, desk.y, desk.w, desk.h * 0.86), &plus, t.dim, CENTER);
        let under = rect(desk.x, desk.y + desk.h * 0.62, desk.w, 30.0 * s);
        canvas.text(tr("New desktop"), under, &strong, t.dim, CENTER);
        self.base = canvas;
    }

    /// A desktop with its name and the titles of its windows, moved by `offset` from its place
    fn draw_desktop(&self, canvas: &mut Canvas, n: u32, offset: (f32, f32)) {
        let (t, s) = (self.theme, self.scale);
        let moved = |r: Rect| rect(r.x + offset.0, r.y + offset.1, r.w, r.h);
        self.draw_name(canvas, n, moved(self.name_area(n)));
        canvas.round_rect(moved(self.desk(n)), 10.0 * s, paint::mix(t.background, t.control, 0.6));
        let small = Font::new("Segoe UI", 14.0 * s, 400);
        for window in self.windows.iter().filter(|window| window.desktop == n) {
            let Rect { x, y, w, .. } = moved(window.area);
            // in the middle and not under the cross, while there is enough room
            let caption = CAPTION * s;
            let side = if w > 5.0 * caption { caption } else { 0.0 };
            let color = if window.opacity < 1.0 { paint::mix(t.background, t.dim, 0.5) } else { t.text };
            canvas.text(&window.title, rect(x + side, y - caption, w - 2.0 * side, caption), &small, color, CENTER);
        }
    }

    fn draw_name(&self, canvas: &mut Canvas, n: u32, area: Rect) {
        let (t, s) = (self.theme, self.scale);
        let strong = Font::new("Segoe UI Semibold", 20.0 * s, 600);
        let name = self.names[n as usize].as_ref().map_or(String::new(), |name| format!(" — {name}"));
        let color = if n == self.current { t.accent } else { t.text };
        let area = rect(area.x + 8.0 * s, area.y, area.w - 8.0 * s, area.h);
        canvas.text(&format!("{}{name}", n + 1), area, &strong, color, LEFT);
    }

    /// Frames and crosses that follow the mouse and the arrow keys
    fn draw_frames(&self, canvas: &mut Canvas) {
        let (t, s) = (self.theme, self.scale);
        self.draw_search(canvas);
        let mut frame = |area: Rect, radius: f32, width: f32, color: Color| {
            canvas.round_frame(area.inset(-width), radius + width, width, color);
        };
        if self.is_desktop(self.current) {
            frame(self.desk(self.current), 10.0 * s, 2.0 * s, t.accent);
        }
        if let Some(carried) = self.carried {
            // an empty place waits for the desktop that flies after the mouse
            frame(self.desk(carried.now), 10.0 * s, 4.0 * s, t.accent);
            self.draw_desktop(canvas, carried.now, self.carry_offset(carried));
            return;
        }
        if let Some(n) = self.selected {
            frame(self.desk(n), 10.0 * s, 4.0 * s, t.text);
        }
        if let Some(window) = self.chosen() {
            frame(window.area, 0.0, 4.0 * s, t.text);
        }
        let dragging = self.dragged().is_some();
        let (window, desktop) = match self.hover {
            Some(Hit::Window(index) | Hit::Close(index)) => (Some(index), Some(self.windows[index].desktop)),
            Some(Hit::Desktop(n) | Hit::Name(n) | Hit::Remove(n)) => (None, Some(n)),
            None => (None, None),
        };
        match (window, desktop) {
            (Some(index), _) if !dragging => frame(self.windows[index].area, 0.0, 4.0 * s, t.accent),
            (_, Some(n)) if !matches!(self.hover, Some(Hit::Name(_))) => frame(self.desk(n), 10.0 * s, 4.0 * s, t.accent),
            _ => {}
        }
        if dragging {
            return;
        }
        let font = Font::new("Segoe UI", 16.0 * s, 400);
        if let Some(Hit::Name(n)) = self.hover {
            let area = self.name_area(n);
            canvas.round_rect(area, 6.0 * s, t.control);
            self.draw_name(canvas, n, rect(area.x, area.y, area.w - area.h, area.h));
            canvas.text("✎", rect(area.x + area.w - area.h, area.y, area.h, area.h), &font, t.text, CENTER);
        }
        if let Some(editor) = &self.editor {
            let (name, field) = (self.name_area(editor.desktop), self.field_area(editor.desktop));
            canvas.round_rect(name, 0.0, t.background);
            let strong = Font::new("Segoe UI Semibold", 20.0 * s, 600);
            let number = rect(name.x + 8.0 * s, name.y, field.x - name.x, name.h);
            canvas.text(&(editor.desktop + 1).to_string(), number, &strong, t.text, LEFT);
            canvas.round_rect(field, 6.0 * s, t.control);
            canvas.round_frame(field, 6.0 * s, 2.0 * s, t.accent);
        }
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

    fn draw_search(&self, canvas: &mut Canvas) {
        let (t, s) = (self.theme, self.scale);
        let area = rect((self.w as f32 - SEARCH.w * s) / 2.0, SEARCH.y * s, SEARCH.w * s, SEARCH.h * s);
        let font = Font::new("Segoe UI", 18.0 * s, 400);
        canvas.round_rect(area, 8.0 * s, t.control);
        if self.query.is_empty() {
            return canvas.text(tr("Type to find a window"), area, &font, t.dim, CENTER);
        }
        let missing = self.found.is_empty();
        canvas.round_frame(area, 8.0 * s, 2.0 * s, if missing { t.error } else { t.accent });
        let text = if missing { fill("{} — nothing found", &[&self.query]) } else { self.query.clone() };
        let area = rect(area.x + 12.0 * s, area.y, area.w - 24.0 * s, area.h);
        canvas.text(&text, area, &font, t.text, CENTER);
    }
}

// ---- Mouse and keyboard ----

/// What to do once the state is free again: actions open and close windows
enum Command {
    Nothing,
    /// close the overview and change nothing
    Cancel,
    Go(u32),
    GoToWindow(HWND, u32),
    Drop(usize, u32),
    Close(HWND),
    Remove(u32),
    Rename(u32),
    Reorder(Carried),
}

impl State {
    fn on_press(&mut self, x: f32, y: f32) {
        self.press = self.hit(x, y).map(|hit| Press { hit, x, y, dragging: false, offset: (0.0, 0.0) });
    }

    fn on_move(&mut self, x: f32, y: f32) {
        let limit = DRAG_START * self.scale;
        let mut started = None;
        if let Some(press) = &mut self.press {
            press.offset = (x - press.x, y - press.y);
            if !press.dragging && press.offset.0.abs().max(press.offset.1.abs()) >= limit {
                press.dragging = true;
                started = Some(press.hit);
            }
        }
        match started {
            Some(Hit::Window(index)) => {
                self.windows[index].picture.raise();
                self.repaint();
            }
            Some(Hit::Desktop(n) | Hit::Name(n)) if self.is_desktop(n) => self.pick_up(n),
            _ => {}
        }
        if let Some(carried) = self.carried {
            return self.carry(carried, self.tile_at(x, y));
        }
        let mut hover = self.hit(x, y);
        if let (Some(index), Some(press)) = (self.dragged(), &self.press) {
            let window = &mut self.windows[index];
            let Rect { x: left, y: top, w, h } = window.area;
            window.now = rect(left + press.offset.0, top + press.offset.1, w, h);
            window.picture.place(window.now, 1.0);
            // under a window only the desktop matters, the one it will get to
            hover = self.tile_at(x, y).map(Hit::Desktop);
        }
        if hover != self.hover {
            self.hover = hover;
            self.repaint();
        }
    }

    fn pick_up(&mut self, n: u32) {
        self.carried = Some(Carried { now: n, from: n });
        self.hover = None;
        for window in self.windows.iter_mut().rev().filter(|window| window.desktop == n) {
            window.picture.raise();
        }
        self.draw_base();
    }

    /// From the place the desktop would take to where it is now, right under the mouse
    fn carry_offset(&self, carried: Carried) -> (f32, f32) {
        let (place, home) = (self.tiles[carried.now as usize], self.tiles[carried.from as usize]);
        let (dx, dy) = self.press.as_ref().map_or((0.0, 0.0), |press| press.offset);
        (home.x - place.x + dx, home.y - place.y + dy)
    }

    /// The desktop follows the mouse, the others make room for it
    fn carry(&mut self, mut carried: Carried, over: Option<u32>) {
        if let Some(n) = over.filter(|n| *n != carried.now && self.is_desktop(*n)) {
            self.shift(carried.now, n);
            carried.now = n;
            self.carried = Some(carried);
            self.arrange();
            self.start(Phase::Move);
        }
        let (dx, dy) = self.carry_offset(carried);
        for window in self.windows.iter_mut().filter(|window| window.desktop == carried.now) {
            let Rect { x, y, w, h } = window.area;
            window.now = rect(x + dx, y + dy, w, h);
            window.picture.place(window.now, window.opacity);
        }
        self.repaint();
    }

    fn on_release(&mut self, x: f32, y: f32) -> Command {
        let released = self.hit(x, y);
        let Some(press) = self.press.take() else { return Command::Nothing };
        if let Some(carried) = self.carried.take() {
            return Command::Reorder(carried);
        }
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
            Hit::Name(n) => Command::Rename(n),
            Hit::Remove(n) => Command::Remove(n),
        }
    }

    /// The middle button closes a window, like a tab in a browser
    fn on_middle(&mut self, x: f32, y: f32) -> Command {
        match self.hit(x, y) {
            Some(Hit::Window(index) | Hit::Close(index)) => Command::Close(self.windows[index].hwnd),
            _ => Command::Nothing,
        }
    }

    fn on_key(&mut self, key: VIRTUAL_KEY) -> Command {
        if !self.query.is_empty() {
            return self.on_search_key(key);
        }
        let count = self.tiles.len() as i32;
        let cols = self.tiles.iter().take_while(|tile| tile.y == self.tiles[0].y).count() as i32;
        let from = self.selected.unwrap_or(self.current);
        let step = match key {
            VK_LEFT => -1,
            VK_RIGHT => 1,
            VK_UP => -cols,
            VK_DOWN => cols,
            VK_RETURN => return Command::Go(from),
            VK_ESCAPE => return Command::Cancel,
            VK_DELETE => return self.selected.map_or(Command::Nothing, Command::Remove),
            VK_F2 if self.is_desktop(from) => return Command::Rename(from),
            _ => return Command::Nothing,
        };
        let to = from as i32 + step;
        if (0..count).contains(&to) {
            self.selected = Some(to as u32);
            self.repaint();
        }
        Command::Nothing
    }

    fn on_search_key(&mut self, key: VIRTUAL_KEY) -> Command {
        let count = self.found.len().max(1);
        match key {
            VK_RETURN => {
                return self.chosen().map_or(Command::Nothing, |window| Command::GoToWindow(window.hwnd, window.desktop))
            }
            VK_RIGHT | VK_DOWN | VK_TAB => self.choice = (self.choice + 1) % count,
            VK_LEFT | VK_UP => self.choice = (self.choice + count - 1) % count,
            VK_BACK => {
                self.query.pop();
                self.on_query();
            }
            VK_ESCAPE => {
                self.query.clear();
                self.on_query();
            }
            _ => {}
        }
        self.repaint();
        Command::Nothing
    }

    /// Letters look for a window. A digit or a space goes to a desktop, unless it continues a word
    fn on_char(&mut self, letter: char) -> Command {
        if letter.is_control() || self.is_leaving() {
            return Command::Nothing;
        }
        if self.query.is_empty() {
            match letter {
                ' ' => return Command::Go(self.selected.unwrap_or(self.current)),
                '1'..='9' if self.is_desktop(letter as u32 - '1' as u32) => {
                    return Command::Go(letter as u32 - '1' as u32)
                }
                _ => {}
            }
        }
        self.query.push(letter);
        self.on_query();
        Command::Nothing
    }

    fn on_query(&mut self) {
        (self.choice, self.selected) = (0, None);
        self.search();
        // a running animation will do it in the next frame
        if self.motion.is_none() {
            self.windows.iter().for_each(|window| window.picture.place(window.now, window.opacity));
        }
    }

    /// Drop the windows that have closed from the list
    fn forget_closed(&mut self) -> bool {
        if self.dragged().is_some() || self.carried.is_some() || self.is_leaving() {
            return false;
        }
        let before = self.windows.len();
        self.windows.retain(|window| unsafe { IsWindowVisible(window.hwnd) }.as_bool());
        let changed = self.windows.len() != before;
        if changed {
            // numbers of the windows have shifted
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
                    // on the new desktop the window comes first
                    let mut window = state.windows.remove(index);
                    window.desktop = n;
                    state.windows.insert(0, window);
                    state.hover = None;
                });
            }
            rearrange();
        }
        Command::Close(hwnd) => {
            // the program may ask whether to save a file, so wait until the window disappears by itself
            if unsafe { PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_err() {
                overlay::show_message(desktops::refused());
            }
        }
        Command::Remove(n) => remove(n),
        Command::Rename(n) => start_rename(n),
        Command::Reorder(Carried { now, from }) => {
            if now != from && !desktops::move_desktop(from, now) {
                with_state(|state| state.shift(now, from));
                overlay::show_message(tr("Windows does not allow moving desktops"));
            }
            rearrange();
        }
    }
}

// ---- Name of a desktop ----

fn start_rename(n: u32) {
    let Some((hwnd, name, area, scale, theme)) = with_state(|state| {
        let name = state.names[n as usize].clone().unwrap_or_default();
        (state.hwnd, name, state.field_area(n), state.scale, state.theme)
    }) else {
        return;
    };
    let height = 27.0 * scale;
    let text = rect(area.x + 10.0 * scale, area.y + (area.h - height) / 2.0, area.w - 20.0 * scale, height);
    let field = Field::new(hwnd, &name, text, Font::new("Segoe UI Semibold", 20.0 * scale, 600), theme);
    let edit = field.edit;
    with_state(|state| {
        state.editor = Some(Editor { field, desktop: n });
        state.hover = None;
        state.repaint();
    });
    let _ = unsafe { SetFocus(edit) };
}

fn finish_rename(save: bool) {
    let Some((hwnd, editor)) = with_state(|state| state.editor.take().map(|editor| (state.hwnd, editor))).flatten()
    else {
        return;
    };
    let (n, name) = (editor.desktop, editor.field.text());
    drop(editor);
    unsafe {
        if GetForegroundWindow() == hwnd {
            let _ = SetFocus(hwnd);
        }
    }
    if save {
        desktops::rename(n, &name);
        lay_out();
    }
    with_state(|state| state.repaint());
}

/// Enter and Esc while a name is being edited
pub fn is_dialog_message(msg: &MSG) -> bool {
    let ours = STATE.with_borrow(|state| {
        let editor = state.as_ref().and_then(|state| state.editor.as_ref());
        editor.is_some_and(|editor| editor.field.edit == msg.hwnd)
    });
    if !ours || msg.message != WM_KEYDOWN {
        return false;
    }
    match VIRTUAL_KEY(msg.wParam.0 as u16) {
        VK_RETURN => finish_rename(true),
        VK_ESCAPE => finish_rename(false),
        _ => return false,
    }
    true
}

/// Smoothly grow desktop `n` to the full screen and close the overview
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
        // go first: the overview disappears with the old desktop, without a flash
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
            // the overview has stayed on the removed desktop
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
            finish_rename(true);
            with_state(|state| state.on_press(x, y));
            SetCapture(hwnd);
        }
        WM_MOUSEMOVE => {
            let (x, y) = point();
            let lost = wp.0 as u32 & MK_LBUTTON == 0;
            if lost {
                cancel_drag(); // the button was released where we could not see it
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
            let key = VIRTUAL_KEY(wp.0 as u16);
            if with_state(|state| state.dragged().is_some() || state.carried.is_some()) == Some(true) {
                if key == VK_ESCAPE {
                    cancel_drag();
                }
                return LRESULT(0);
            }
            let command = with_state(|state| state.on_key(key));
            execute(command.unwrap_or(Command::Nothing));
        }
        WM_CHAR => {
            let letter = char::from_u32(wp.0 as u32).unwrap_or('\0');
            let command = with_state(|state| state.on_char(letter));
            execute(command.unwrap_or(Command::Nothing));
        }
        WM_CTLCOLOREDIT => {
            return STATE.with_borrow(|state| {
                let editor = state.as_ref().and_then(|state| state.editor.as_ref());
                editor.map_or(LRESULT(0), |editor| editor.field.colors(wp))
            })
        }
        WM_TIMER => {
            if with_state(State::forget_closed) == Some(true) {
                rearrange();
            }
        }
        // another window became active
        WM_ACTIVATE if wp.0 as u32 & 0xFFFF == WA_INACTIVE => {
            if with_state(|state| state.removing) != Some(true) {
                finish_rename(true);
                close();
            }
        }
        WM_CLOSE => execute(Command::Cancel),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

/// Put the dragged window or desktop back
fn cancel_drag() {
    let dragged = with_state(|state| {
        let window = state.dragged().is_some();
        state.press = None;
        let Some(Carried { now, from }) = state.carried.take() else { return window };
        state.shift(now, from);
        state.arrange();
        true
    });
    if dragged == Some(true) {
        start(Phase::Move);
    }
}
