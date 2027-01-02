//! A small window after sign-in: which programs were open and one button to open them all.
//! It does not take the focus, so it cannot be answered by accident.
use super::{forget_waiting, open_all, waiting, Program};
use crate::lang::{fill, tr};
use crate::paint::{mix, paint_window, rect, Canvas, Font, Rect, Theme};
use crate::win::{create_window, main_window, place_on_screen, register_class, use_dark_title};
use crate::APP_NAME;
use std::cell::RefCell;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// Sizes at 100% scale
const WIDTH: f32 = 480.0;
const MARGIN: f32 = 28.0;
const TITLE: f32 = 64.0;
const ROW: f32 = 34.0;
const BUTTON: f32 = 44.0;
/// More programs than that become one line “and 3 more”
const MAX_ROWS: usize = 10;
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0);

#[derive(Clone, Copy, PartialEq)]
enum Button {
    Open,
    No,
}

struct State {
    hwnd: HWND,
    scale: f32,
    theme: Theme,
    /// name and desktop
    rows: Vec<(String, String)>,
    hover: Option<Button>,
}

thread_local!(static STATE: RefCell<Option<State>> = const { RefCell::new(None) });

fn rows() -> Vec<(String, String)> {
    let row = |program: Program| {
        let desktop = program.desktop().map(|n| fill("Desktop {}", &[&(n + 1)]));
        (program.name, desktop.unwrap_or_default())
    };
    let mut rows: Vec<_> = waiting().into_iter().map(row).collect();
    if rows.len() > MAX_ROWS {
        let more = rows.len() - (MAX_ROWS - 1);
        rows.truncate(MAX_ROWS - 1);
        rows.push((fill("and {} more", &[&more]), String::new()));
    }
    rows
}

fn height(rows: usize) -> f32 {
    TITLE + ROW * rows as f32 + 20.0 + BUTTON + MARGIN
}

pub fn show() {
    close();
    let class = w!("VirtualDesktopSwitcherSession");
    register_class(class, Some(window_proc));
    let rows = rows();
    let (place, scale) = place_on_screen(WIDTH, height(rows.len()), STYLE);
    let hwnd = create_window(WS_EX_TOPMOST, class, APP_NAME, STYLE, place, Some(main_window()), 0);
    let theme = Theme::current();
    use_dark_title(hwnd, theme.dark);
    STATE.set(Some(State { hwnd, scale, theme, rows, hover: None }));
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
}

pub fn close() {
    if let Some(state) = STATE.take() {
        let _ = unsafe { DestroyWindow(state.hwnd) };
    }
}

/// Some of the programs may have started in the meantime
pub fn refresh() {
    let Some((hwnd, old)) = STATE.with_borrow(|state| state.as_ref().map(|s| (s.hwnd, s.rows.clone()))) else {
        return;
    };
    let rows = rows();
    if rows.is_empty() {
        close();
    } else if rows != old {
        let ((x, y, w, h), _) = place_on_screen(WIDTH, height(rows.len()), STYLE);
        STATE.with_borrow_mut(|state| {
            if let Some(state) = state {
                state.rows = rows;
            }
        });
        unsafe {
            let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

impl State {
    fn button(&self, button: Button) -> Rect {
        let s = self.scale;
        let (x, w) = match button {
            Button::Open => (MARGIN, 260.0),
            Button::No => (MARGIN + 260.0 + 12.0, WIDTH - 2.0 * MARGIN - 260.0 - 12.0),
        };
        rect(x * s, (height(self.rows.len()) - MARGIN - BUTTON) * s, w * s, BUTTON * s)
    }

    fn hit(&self, lp: LPARAM) -> Option<Button> {
        let (x, y) = ((lp.0 & 0xFFFF) as i16 as f32, (lp.0 >> 16 & 0xFFFF) as i16 as f32);
        [Button::Open, Button::No].into_iter().find(|button| self.button(*button).contains(x, y))
    }

    fn draw(&self, canvas: &mut Canvas) {
        const LEFT: DRAW_TEXT_FORMAT =
            DRAW_TEXT_FORMAT(DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0);
        const RIGHT: DRAW_TEXT_FORMAT = DRAW_TEXT_FORMAT(DT_RIGHT.0 | DT_VCENTER.0 | DT_SINGLELINE.0);
        const CENTER: DRAW_TEXT_FORMAT = DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0);
        let (t, s) = (self.theme, self.scale);
        let (x, w) = (MARGIN * s, (WIDTH - 2.0 * MARGIN) * s);
        let strong = Font::new("Segoe UI Semibold", 20.0 * s, 600);
        let text = Font::new("Segoe UI", 17.0 * s, 400);
        canvas.fill(t.background);
        canvas.text(tr("Open what was open before?"), rect(x, 8.0 * s, w, (TITLE - 12.0) * s), &strong, t.text, LEFT);
        for (index, (name, desktop)) in self.rows.iter().enumerate() {
            let y = (TITLE + ROW * index as f32) * s;
            let side = 110.0 * s;
            canvas.text(name, rect(x, y, w - side, ROW * s), &text, t.text, LEFT);
            canvas.text(desktop, rect(x + w - side, y, side, ROW * s), &text, t.dim, RIGHT);
        }
        let buttons = [
            (Button::Open, tr("Open all"), t.accent, t.on_accent),
            (Button::No, tr("No"), t.control, t.text),
        ];
        let strong = Font::new("Segoe UI Semibold", 17.0 * s, 600);
        for (button, label, back, color) in buttons {
            let back = if self.hover == Some(button) { mix(back, t.text, 0.12) } else { back };
            canvas.round_rect(self.button(button), 6.0 * s, back);
            canvas.text(label, self.button(button), &strong, color, CENTER);
        }
    }
}

fn answer(button: Option<Button>) {
    match button {
        Some(Button::Open) => open_all(),
        Some(Button::No) => forget_waiting(),
        None => {}
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let hit = || STATE.with_borrow(|state| state.as_ref().and_then(|state| state.hit(lp)));
    let set_hover = |hover: Option<Button>| {
        let changed = STATE.with_borrow_mut(|state| {
            state.as_mut().is_some_and(|state| std::mem::replace(&mut state.hover, hover) != hover)
        });
        if changed {
            let _ = InvalidateRect(hwnd, None, false);
        }
    };
    match msg {
        WM_PAINT => paint_window(hwnd, |canvas| {
            STATE.with_borrow(|state| {
                if let Some(state) = state {
                    state.draw(canvas);
                }
            })
        }),
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEMOVE => {
            set_hover(hit());
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut track);
        }
        WM_MOUSELEAVE => set_hover(None),
        WM_LBUTTONUP => answer(hit()),
        // only after a click on the window: it does not take the focus itself
        WM_KEYDOWN => match VIRTUAL_KEY(wp.0 as u16) {
            VK_RETURN => answer(Some(Button::Open)),
            VK_ESCAPE => answer(Some(Button::No)),
            _ => {}
        },
        // the cross only puts it away: the tray menu still offers the programs
        WM_CLOSE => close(),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}
