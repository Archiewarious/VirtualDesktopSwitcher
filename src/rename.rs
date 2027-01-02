//! A small window with one text box: the name of the current desktop.
use crate::field::Field;
use crate::lang::{fill, tr};
use crate::paint::{paint_window, rect, Font, Theme};
use crate::win::{create_window, main_window, place_on_screen, register_class, use_dark_title};
use crate::{desktops, overlay};
use std::cell::RefCell;
use windows::core::{w, GUID};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VIRTUAL_KEY, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::*;

// Sizes at 100% scale
const WIDTH: f32 = 420.0;
const HEIGHT: f32 = 116.0;
const MARGIN: f32 = 24.0;
const FIELD: f32 = 44.0;
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0);

struct State {
    hwnd: HWND,
    field: Field,
    desktop: GUID,
    scale: f32,
    theme: Theme,
    hint: Font,
}

thread_local!(static STATE: RefCell<Option<State>> = const { RefCell::new(None) });

pub fn show(number: u32, desktop: GUID) {
    close();
    let class = w!("VirtualDesktopSwitcherRename");
    register_class(class, Some(window_proc));
    let (place, scale) = place_on_screen(WIDTH, HEIGHT, STYLE);
    let title = fill("Name of desktop {}", &[&(number + 1)]);
    let hwnd = create_window(WS_EX_TOPMOST, class, &title, STYLE, place, Some(main_window()), 0);
    let theme = Theme::current();
    use_dark_title(hwnd, theme.dark);
    let s = scale;
    // a little smaller than the frame drawn under it
    let area = rect((MARGIN + 12.0) * s, (MARGIN + 5.0) * s, (WIDTH - 2.0 * MARGIN - 24.0) * s, (FIELD - 18.0) * s);
    let name = desktops::name(number).unwrap_or_default();
    let field = Field::new(hwnd, &name, area, Font::new("Segoe UI", 18.0 * s, 400), theme);
    let edit = field.edit;
    let hint = Font::new("Segoe UI", 13.0 * s, 400);
    STATE.set(Some(State { hwnd, field, desktop, scale, theme, hint }));
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        desktops::activate(hwnd);
        let _ = SetFocus(edit);
    }
}

fn close() {
    if let Some(state) = STATE.take() {
        let _ = unsafe { DestroyWindow(state.hwnd) };
    }
}

fn save() {
    let Some((name, desktop)) = STATE.with_borrow(|state| state.as_ref().map(|s| (s.field.text(), s.desktop))) else {
        return;
    };
    close();
    if winvd::get_desktop(desktop).set_name(&name).is_ok() {
        if let Ok(number) = winvd::get_desktop(desktop).get_index() {
            overlay::show(number);
        }
    }
}

/// Enter and Esc in the text box
pub fn is_dialog_message(msg: &MSG) -> bool {
    let ours = STATE.with_borrow(|state| state.as_ref().is_some_and(|state| state.field.edit == msg.hwnd));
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
                    canvas.text(tr("Enter — save, Esc — cancel"), area, hint, theme.dim, format);
                })
            });
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_CTLCOLOREDIT => {
            return STATE.with_borrow(|state| state.as_ref().map_or(LRESULT(0), |state| state.field.colors(wp)))
        }
        WM_SETFOCUS => {
            let edit = STATE.with_borrow(|state| state.as_ref().map(|state| state.field.edit));
            if let Some(edit) = edit {
                let _ = SetFocus(edit);
            }
        }
        WM_CLOSE => close(),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}
