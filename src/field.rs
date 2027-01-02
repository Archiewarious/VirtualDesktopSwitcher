//! A text box for the name of a desktop. It is a standard Windows control, so the cursor keys,
//! the clipboard and the screen magnifier work in it; the window around it draws the frame.
use crate::paint::{Font, Rect, Theme};
use crate::win::create_window;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::WindowsAndMessaging::*;

const MAX_LENGTH: usize = 50;
const EM_LIMITTEXT: u32 = 0xC5;

pub struct Field {
    pub edit: HWND,
    theme: Theme,
    brush: HBRUSH,
    // the font must live as long as the control
    _font: Font,
}

fn colorref(color: u32) -> COLORREF {
    COLORREF((color & 0xFF) << 16 | color & 0xFF00 | color >> 16)
}

impl Field {
    /// `area` is the place of the text, without the frame
    pub fn new(parent: HWND, text: &str, area: Rect, font: Font, theme: Theme) -> Field {
        let px = |value: f32| value.round() as i32;
        let place = (px(area.x), px(area.y), px(area.w), px(area.h));
        let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
        let edit = create_window(WINDOW_EX_STYLE(0), w!("EDIT"), text, style, place, Some(parent), 1);
        unsafe {
            SendMessageW(edit, WM_SETFONT, WPARAM(font.handle().0 as usize), LPARAM(1));
            SendMessageW(edit, EM_LIMITTEXT, WPARAM(MAX_LENGTH), LPARAM(0));
            SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(-1));
            let brush = CreateSolidBrush(colorref(theme.control));
            Field { edit, theme, brush, _font: font }
        }
    }

    pub fn text(&self) -> String {
        let mut text = [0u16; MAX_LENGTH + 1];
        let len = unsafe { GetWindowTextW(self.edit, &mut text) } as usize;
        String::from_utf16_lossy(&text[..len]).trim().to_string()
    }

    /// Answer to WM_CTLCOLOREDIT
    pub fn colors(&self, dc: WPARAM) -> LRESULT {
        let dc = HDC(dc.0 as _);
        unsafe {
            SetTextColor(dc, colorref(self.theme.text));
            SetBkColor(dc, colorref(self.theme.control));
        }
        LRESULT(self.brush.0 as isize)
    }
}

impl Drop for Field {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.edit);
            let _ = DeleteObject(self.brush);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_red_and_blue() {
        assert_eq!(colorref(0x112233).0, 0x332211);
    }
}
