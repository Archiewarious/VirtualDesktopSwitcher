//! Маленькое окно с одним полем: название текущего стола.
use crate::paint::{paint_window, rect, Font, Theme};
use crate::win::{create_window, main_window, place_on_screen, register_class, use_dark_title};
use crate::{desktops, overlay};
use std::cell::RefCell;
use windows::core::{w, GUID};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VIRTUAL_KEY, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::*;

// Размеры для масштаба 100%
const WIDTH: f32 = 420.0;
const HEIGHT: f32 = 116.0;
const MARGIN: f32 = 24.0;
const FIELD: f32 = 44.0;
const MAX_LENGTH: usize = 50;
const EM_LIMITTEXT: u32 = 0xC5;
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0);

struct State {
    hwnd: HWND,
    edit: HWND,
    desktop: GUID,
    scale: f32,
    theme: Theme,
    brush: HBRUSH,
    hint: Font,
    // шрифт поля должен жить, пока живо окно
    _font: Font,
}

thread_local!(static STATE: RefCell<Option<State>> = const { RefCell::new(None) });

fn colorref(color: u32) -> COLORREF {
    COLORREF((color & 0xFF) << 16 | color & 0xFF00 | color >> 16)
}

pub fn show(number: u32, desktop: GUID) {
    close();
    let class = w!("VirtualDesktopSwitcherRename");
    register_class(class, Some(window_proc));
    let (place, scale) = place_on_screen(WIDTH, HEIGHT, STYLE);
    let hwnd =
        create_window(WS_EX_TOPMOST, class, &format!("Название стола {}", number + 1), STYLE, place, Some(main_window()), 0);
    let theme = Theme::current();
    use_dark_title(hwnd, theme.dark);
    let px = |value: f32| (value * scale).round() as i32;
    let font = Font::new("Segoe UI", 18.0 * scale, 400);
    // поле чуть меньше нарисованной под ним рамки
    let (x, y) = (px(MARGIN + 12.0), px(MARGIN - 4.0 + 9.0));
    let size = (x, y, px(WIDTH - 2.0 * MARGIN - 24.0), px(FIELD - 18.0));
    let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
    let name = desktops::name(number).unwrap_or_default();
    let edit = create_window(WINDOW_EX_STYLE(0), w!("EDIT"), &name, style, size, Some(hwnd), 1);
    unsafe {
        SendMessageW(edit, WM_SETFONT, WPARAM(font.handle().0 as usize), LPARAM(1));
        SendMessageW(edit, EM_LIMITTEXT, WPARAM(MAX_LENGTH), LPARAM(0));
        SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(-1));
        let brush = CreateSolidBrush(colorref(theme.control));
        let hint = Font::new("Segoe UI", 13.0 * scale, 400);
        STATE.set(Some(State { hwnd, edit, desktop, scale, theme, brush, hint, _font: font }));
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        desktops::activate(hwnd);
        let _ = SetFocus(edit);
    }
}

fn close() {
    if let Some(state) = STATE.take() {
        unsafe {
            let _ = DestroyWindow(state.hwnd);
            let _ = DeleteObject(state.brush);
        }
    }
}

fn save() {
    let Some((edit, desktop)) = STATE.with_borrow(|state| state.as_ref().map(|s| (s.edit, s.desktop))) else {
        return;
    };
    let mut text = [0u16; MAX_LENGTH + 1];
    let len = unsafe { GetWindowTextW(edit, &mut text) } as usize;
    let name = String::from_utf16_lossy(&text[..len]);
    close();
    if winvd::get_desktop(desktop).set_name(name.trim()).is_ok() {
        if let Ok(number) = winvd::get_desktop(desktop).get_index() {
            overlay::show(number);
        }
    }
}

/// Enter и Esc в поле
pub fn is_dialog_message(msg: &MSG) -> bool {
    let ours = STATE.with_borrow(|state| state.as_ref().is_some_and(|state| state.edit == msg.hwnd));
    if !ours || msg.message != WM_KEYDOWN {
        return false;
    }
    match VIRTUAL_KEY(msg.wParam.0 as u16) {
        VK_RETURN => save(),
        VK_ESCAPE => close(),
        _ => return false,
    }
    true
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_window(hwnd, |canvas| {
                STATE.with_borrow(|state| {
                    let Some(State { theme, scale: s, hint, .. }) = state else { return };
                    canvas.fill(theme.background);
                    let width = WIDTH - 2.0 * MARGIN;
                    let field = rect(MARGIN * s, (MARGIN - 4.0) * s, width * s, FIELD * s);
                    canvas.round_rect(field, 6.0 * s, theme.control);
                    canvas.round_frame(field, 6.0 * s, 2.0 * s, theme.accent);
                    let area = rect(MARGIN * s, (MARGIN + FIELD) * s, width * s, 28.0 * s);
                    let format = DT_LEFT | DT_VCENTER | DT_SINGLELINE;
                    canvas.text("Enter — сохранить, Esc — отмена", area, hint, theme.dim, format);
                })
            });
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_CTLCOLOREDIT => {
            return STATE.with_borrow(|state| {
                let Some(state) = state else { return LRESULT(0) };
                let dc = HDC(wp.0 as _);
                SetTextColor(dc, colorref(state.theme.text));
                SetBkColor(dc, colorref(state.theme.control));
                LRESULT(state.brush.0 as isize)
            })
        }
        WM_SETFOCUS => {
            let edit = STATE.with_borrow(|state| state.as_ref().map(|state| state.edit));
            if let Some(edit) = edit {
                let _ = SetFocus(edit);
            }
        }
        WM_CLOSE => close(),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_red_and_blue() {
        assert_eq!(colorref(0x112233).0, 0x332211);
    }
}
