//! Оверлей: номер стола (или короткое сообщение) поверх всех окон, затем плавно гаснет.
use crate::paint::{paint_window, rect, Canvas, Font, Theme};
use crate::win::{create_window, main_window, register_class};
use crate::{config, desktops, TIMER_OVERLAY};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;

const ALPHA: u8 = 235;
const FADE_INTERVAL_MS: u32 = 16;
const FADE_STEP: u8 = 16;

// Размеры для масштаба 100%
const WIDTH: f32 = 220.0;
const HEIGHT: f32 = 150.0;
const NAME_HEIGHT: f32 = 26.0;
const MESSAGE_HEIGHT: f32 = 64.0;

enum Content {
    Desktop { number: u32, count: u32, name: Option<String> },
    Message(String),
}

struct View {
    content: Content,
    theme: Theme,
    scale: f32,
}

thread_local! {
    static WINDOW: Cell<Option<HWND>> = const { Cell::new(None) };
    static VIEW: RefCell<Option<View>> = const { RefCell::new(None) };
    static CURRENT_ALPHA: Cell<u8> = const { Cell::new(0) };
}

/// Окно создаётся один раз, при первом показе
fn window() -> HWND {
    if let Some(hwnd) = WINDOW.get() {
        return hwnd;
    }
    let class = w!("VirtualDesktopSwitcherOverlay");
    register_class(class, Some(overlay_proc));
    // клики проходят насквозь, фокус оверлей никогда не забирает
    let ex_style =
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
    let hwnd = create_window(ex_style, class, "", WS_POPUP, (0, 0, 0, 0), None, 0);
    let corners = DWMWCP_ROUND;
    let value = &corners as *const _ as *const c_void;
    let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, value, 4) };
    WINDOW.set(Some(hwnd));
    hwnd
}

/// Подготовить окно и шрифты заранее, чтобы и первый показ был мгновенным
pub fn warm_up() {
    window();
    let content = Content::Desktop { number: 1, count: 1, name: Some("А".to_string()) };
    draw(&mut Canvas::new(8, 8), &View { content, theme: Theme::current(), scale: 1.0 });
}

pub fn show(desktop: u32) {
    let config = config::get();
    if config.overlay {
        let name = if config.overlay_name { desktops::name(desktop) } else { None };
        present(Content::Desktop { number: desktop + 1, count: desktops::count(), name });
    }
}

pub fn show_message(text: &str) {
    present(Content::Message(text.to_string()));
}

fn present(content: Content) {
    let config = config::get();
    let hwnd = window();
    unsafe {
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);

        let scale = dpi as f32 / 96.0 * config.overlay_size as f32 / 100.0;
        let (w, h) = match &content {
            Content::Desktop { name: Some(_), .. } => (WIDTH, HEIGHT + NAME_HEIGHT),
            Content::Desktop { .. } => (WIDTH, HEIGHT),
            Content::Message(text) => {
                let width = Canvas::new(1, 1).text_width(text, &message_font(1.0));
                (width + 48.0, MESSAGE_HEIGHT)
            }
        };
        let area = info.rcWork;
        let (w, h) = ((w * scale).round() as i32, (h * scale).round() as i32);
        let (x, y) = if config.overlay_at_cursor {
            // под курсором, но целиком на мониторе
            let below = cursor.y + (28.0 * dpi as f32 / 96.0) as i32;
            let y = if below + h > area.bottom { cursor.y - h - 12 } else { below };
            (cursor.x - w / 2, y)
        } else {
            (area.left + (area.right - area.left - w) / 2, area.top + (area.bottom - area.top - h) / 2)
        };
        let x = x.min(area.right - w).max(area.left);
        let y = y.min(area.bottom - h).max(area.top);

        VIEW.set(Some(View { content, theme: Theme::current(), scale }));
        set_alpha(hwnd, ALPHA);
        let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOCOPYBITS;
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, flags);
        let _ = InvalidateRect(hwnd, None, false);
        let _ = UpdateWindow(hwnd);
        SetTimer(main_window(), TIMER_OVERLAY, config.overlay_ms, None);
    }
}

/// Шаг затухания
pub fn on_timer() {
    let Some(hwnd) = WINDOW.get() else { return };
    let alpha = CURRENT_ALPHA.get().saturating_sub(FADE_STEP);
    unsafe {
        if alpha == 0 {
            let _ = KillTimer(main_window(), TIMER_OVERLAY);
            let _ = ShowWindow(hwnd, SW_HIDE);
            return;
        }
        set_alpha(hwnd, alpha);
        SetTimer(main_window(), TIMER_OVERLAY, FADE_INTERVAL_MS, None);
    }
}

fn set_alpha(hwnd: HWND, alpha: u8) {
    CURRENT_ALPHA.set(alpha);
    let _ = unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA) };
}

fn message_font(scale: f32) -> Font {
    Font::new("Segoe UI Variable Text", 19.0 * scale, 600)
}

fn draw(canvas: &mut Canvas, view: &View) {
    let (theme, s) = (view.theme, view.scale);
    let (w, h) = (canvas.w as f32, canvas.h as f32);
    let centered = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS;
    canvas.fill(theme.background);
    match &view.content {
        Content::Message(text) => {
            canvas.text(text, rect(0.0, 0.0, w, h), &message_font(s), theme.text, centered);
        }
        Content::Desktop { number, count, name } => {
            let font = Font::new("Segoe UI", 92.0 * s, 700);
            let area = rect(0.0, 0.0, w, 118.0 * s);
            canvas.text(&number.to_string(), area, &font, theme.text, centered);
            if let Some(name) = name {
                let font = Font::new("Segoe UI Variable Text", 17.0 * s, 400);
                let area = rect(12.0 * s, 112.0 * s, w - 24.0 * s, NAME_HEIGHT * s);
                canvas.text(name, area, &font, theme.dim, centered);
            }
            draw_dots(canvas, theme, s, number - 1, *count);
        }
    }
}

/// Ряд точек — по одной на стол, текущий вытянут и покрашен в цвет Windows
fn draw_dots(canvas: &mut Canvas, theme: Theme, s: f32, current: u32, count: u32) {
    let count = count.clamp(1, 20) as f32;
    let (dot, active, mut gap) = (9.0 * s, 26.0 * s, 8.0 * s);
    let room = canvas.w as f32 - 24.0 * s;
    if count > 1.0 {
        gap = gap.min((room - active - dot * (count - 1.0)) / (count - 1.0));
    }
    let total = active + (dot + gap) * (count - 1.0);
    let mut x = (canvas.w as f32 - total) / 2.0;
    let y = canvas.h as f32 - 26.0 * s;
    for i in 0..count as u32 {
        let (width, color) = if i == current { (active, theme.accent) } else { (dot, theme.dim) };
        canvas.round_rect(rect(x, y, width, dot), dot / 2.0, color);
        x += width + gap;
    }
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_window(hwnd, |canvas| {
                VIEW.with_borrow(|view| {
                    if let Some(view) = view {
                        draw(canvas, view);
                    }
                })
            });
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
