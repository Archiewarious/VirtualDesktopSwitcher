//! Drawing in memory: smooth rounded shapes and GDI text. No extra DLLs, so the program
//! stays small and starts instantly.
use crate::config::{self, ThemeChoice};
use crate::win::registry_bytes;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;

/// Color 0xRRGGBB
pub type Color = u32;

/// A mix: 0 — only `a`, 1 — only `b`
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let channel = |shift: u32| {
        let (a, b) = ((a >> shift & 0xFF) as f32, (b >> shift & 0xFF) as f32);
        ((a + (b - a) * t).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub background: Color,
    pub border: Color,
    pub control: Color,
    pub text: Color,
    pub dim: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub error: Color,
}

impl Theme {
    pub fn current() -> Theme {
        let dark = match config::get().theme {
            ThemeChoice::Dark => true,
            ThemeChoice::Light => false,
            ThemeChoice::System => {
                let path = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
                let light = registry_bytes(path, w!("AppsUseLightTheme"));
                light.is_none_or(|value| value.first() == Some(&0))
            }
        };
        // Windows palette: 8 shades of the accent color from light to dark, 4 bytes of RGBA each
        let path = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent");
        let palette = registry_bytes(path, w!("AccentPalette")).unwrap_or_default();
        let shade = |index: usize, default: Color| match palette.get(index * 4..index * 4 + 3) {
            Some(&[r, g, b]) => (r as u32) << 16 | (g as u32) << 8 | b as u32,
            _ => default,
        };
        if dark {
            Theme {
                dark,
                background: 0x202020,
                border: 0x3D3D3D,
                control: 0x3A3A3A,
                text: 0xFFFFFF,
                dim: 0xB4B4B4,
                accent: shade(1, 0x4CC2FF),
                on_accent: 0x000000,
                error: 0xFF99A4,
            }
        } else {
            Theme {
                dark,
                background: 0xF3F3F3,
                border: 0xD9D9D9,
                control: 0xEAEAEA,
                text: 0x1A1A1A,
                dim: 0x5C5C5C,
                accent: shade(4, 0x0067C0),
                on_accent: 0xFFFFFF,
                error: 0xC42B1C,
            }
        }
    }
}

pub struct Font(HFONT);

impl Font {
    /// The height is in pixels
    pub fn new(face: &str, height: f32, weight: i32) -> Font {
        let mut lf = LOGFONTW {
            lfHeight: -height.round() as i32,
            lfWeight: weight,
            lfCharSet: DEFAULT_CHARSET,
            lfQuality: CLEARTYPE_QUALITY,
            ..Default::default()
        };
        for (slot, ch) in lf.lfFaceName.iter_mut().zip(face.encode_utf16()) {
            *slot = ch;
        }
        Font(unsafe { CreateFontIndirectW(&lf) })
    }

    pub fn handle(&self) -> HFONT {
        self.0
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(self.0) };
    }
}

/// A rectangle in pixels: x, y, width, height
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub fn inset(self, by: f32) -> Rect {
        rect(self.x + by, self.y + by, self.w - 2.0 * by, self.h - 2.0 * by)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }

    /// How much of the point is inside the rounded rectangle: 0 — outside, 1 — inside
    fn coverage(&self, radius: f32, px: f32, py: f32) -> f32 {
        let radius = radius.min(self.w / 2.0).min(self.h / 2.0);
        let dx = (px - self.x - self.w / 2.0).abs() - (self.w / 2.0 - radius);
        let dy = (py - self.y - self.h / 2.0).abs() - (self.h / 2.0 - radius);
        let distance = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
        (0.5 - distance).clamp(0.0, 1.0)
    }
}

pub struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub w: i32,
    pub h: i32,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Canvas {
        let (w, h) = (w.max(1), h.max(1));
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bitmap =
                CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0).expect("CreateDIBSection");
            let old = SelectObject(dc, bitmap);
            SetBkMode(dc, TRANSPARENT);
            Canvas { dc, bitmap, old, bits: bits as *mut u32, w, h }
        }
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize)
        }
    }

    pub fn fill(&mut self, color: Color) {
        self.pixels().fill(color);
    }

    /// Paint the area `bounds` with a color whose opacity is `alpha(x, y)`
    fn blend(&mut self, bounds: Rect, color: Color, alpha: impl Fn(f32, f32) -> f32) {
        let (w, h) = (self.w, self.h);
        let (x0, x1) = (bounds.x.floor().max(0.0) as i32, (bounds.x + bounds.w).ceil().min(w as f32) as i32);
        let (y0, y1) = (bounds.y.floor().max(0.0) as i32, (bounds.y + bounds.h).ceil().min(h as f32) as i32);
        let pixels = self.pixels();
        for y in y0..y1 {
            for x in x0..x1 {
                let a = alpha(x as f32 + 0.5, y as f32 + 0.5);
                if a > 0.0 {
                    let pixel = &mut pixels[(y * w + x) as usize];
                    *pixel = mix(*pixel, color, a);
                }
            }
        }
    }

    /// Shape `r` with rounded corners: the edges are smooth, and the flat middle (`edge` away from
    /// the border) is filled at once or, if `center` is None, skipped. On large shapes this is
    /// tens of times faster than computing every point
    fn shape(&mut self, r: Rect, edge: f32, color: Color, center: Option<Color>, alpha: impl Fn(f32, f32) -> f32) {
        let middle = r.inset(edge.ceil() + 1.0);
        if middle.w < 1.0 || middle.h < 1.0 {
            return self.blend(r, color, alpha);
        }
        let (x0, y0) = (middle.x.ceil(), middle.y.ceil());
        let (x1, y1) = ((middle.x + middle.w).floor(), (middle.y + middle.h).floor());
        let (right, bottom) = (r.x + r.w, r.y + r.h);
        self.blend(rect(r.x, r.y, r.w, y0 - r.y), color, &alpha);
        self.blend(rect(r.x, y1, r.w, bottom - y1), color, &alpha);
        self.blend(rect(r.x, y0, x0 - r.x, y1 - y0), color, &alpha);
        self.blend(rect(x1, y0, right - x1, y1 - y0), color, &alpha);
        if let Some(center) = center {
            let (w, h) = (self.w as f32, self.h as f32);
            let (from, to) = (x0.clamp(0.0, w) as usize, x1.clamp(0.0, w) as usize);
            let width = self.w as usize;
            let pixels = self.pixels();
            for y in y0.clamp(0.0, h) as usize..y1.clamp(0.0, h) as usize {
                pixels[y * width + from..y * width + to].fill(center);
            }
        }
    }

    pub fn round_rect(&mut self, r: Rect, radius: f32, color: Color) {
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
        self.shape(r, radius, color, Some(color), |x, y| r.coverage(radius, x, y));
    }

    /// A frame of `width` inside the rectangle
    pub fn round_frame(&mut self, r: Rect, radius: f32, width: f32, color: Color) {
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
        let inner = r.inset(width);
        let inner_radius = (radius - width).max(0.0);
        let alpha = |x, y| r.coverage(radius, x, y) - inner.coverage(inner_radius, x, y);
        self.shape(r, radius.max(width), color, None, alpha);
    }

    /// Letters are drawn with ClearType on a separate black canvas, and its three color channels are
    /// averaged: the edges are smooth and have no color fringe, which a screen magnifier would show
    pub fn text(&mut self, text: &str, r: Rect, font: &Font, color: Color, format: DRAW_TEXT_FORMAT) {
        if text.is_empty() {
            return; // DrawText fails on an empty string
        }
        let mut text: Vec<u16> = text.encode_utf16().collect();
        let (x, y) = (r.x.round(), r.y.round());
        let mut glyphs = Canvas::new(r.w.round() as i32, r.h.round() as i32);
        glyphs.fill(0);
        unsafe {
            let mut area = RECT { left: 0, top: 0, right: glyphs.w, bottom: glyphs.h };
            let old = SelectObject(glyphs.dc, font.0);
            SetTextColor(glyphs.dc, COLORREF(0xFFFFFF));
            DrawTextW(glyphs.dc, &mut text, &mut area, format | DT_NOPREFIX);
            SelectObject(glyphs.dc, old);
        }
        let (w, h) = (glyphs.w, glyphs.h);
        let mask = glyphs.pixels();
        self.blend(rect(x, y, w as f32, h as f32), color, |px, py| {
            let pixel = mask[((py - y) as i32 * w + (px - x) as i32) as usize];
            ((pixel & 0xFF) + (pixel >> 8 & 0xFF) + (pixel >> 16 & 0xFF)) as f32 / 765.0
        });
    }

    pub fn text_width(&self, text: &str, font: &Font) -> f32 {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut size = SIZE::default();
        unsafe {
            let old = SelectObject(self.dc, font.0);
            let _ = GetTextExtentPoint32W(self.dc, &text, &mut size);
            SelectObject(self.dc, old);
        }
        size.cx as f32
    }

    /// A finished picture for CreateIconIndirect; the canvas cannot be drawn on after that
    pub fn finish(&mut self) -> HBITMAP {
        unsafe { SelectObject(self.dc, self.old) };
        self.bitmap
    }

    /// Copy another canvas of the same size
    pub fn copy_from(&mut self, other: &Canvas) {
        other.copy_to(self.dc);
    }

    pub fn copy_to(&self, dc: HDC) {
        let _ = unsafe { BitBlt(dc, 0, 0, self.w, self.h, self.dc, 0, 0, SRCCOPY) };
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Answer to WM_PAINT: draw the window in one piece, without flicker
pub fn paint_window(hwnd: windows::Win32::Foundation::HWND, draw: impl FnOnce(&mut Canvas)) {
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    unsafe {
        let mut area = RECT::default();
        let _ = GetClientRect(hwnd, &mut area);
        let mut info = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut info);
        let mut canvas = Canvas::new(area.right, area.bottom);
        draw(&mut canvas);
        canvas.copy_to(dc);
        let _ = EndPaint(hwnd, &info);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixes_colors() {
        assert_eq!(mix(0x000000, 0xFFFFFF, 0.0), 0x000000);
        assert_eq!(mix(0x102030, 0xFFFFFF, 1.0), 0xFFFFFF);
        assert_eq!(mix(0x000000, 0xFF0080, 0.5), 0x800040);
    }

    /// The fast filling of the middle must not change the picture
    #[test]
    fn fast_shapes_match_slow_ones() {
        for (area, radius) in [(rect(3.3, 2.7, 60.5, 41.2), 9.0), (rect(-5.0, 4.0, 90.0, 30.0), 0.0)] {
            let (mut fast, mut slow) = (Canvas::new(70, 50), Canvas::new(70, 50));
            fast.fill(0x204060);
            slow.fill(0x204060);
            fast.round_rect(area, radius, 0xFFC080);
            slow.blend(area, 0xFFC080, |x, y| area.coverage(radius, x, y));
            fast.round_frame(area, radius, 3.0, 0x10F020);
            let (inner, inner_radius) = (area.inset(3.0), (radius - 3.0f32).max(0.0));
            slow.blend(area, 0x10F020, |x, y| {
                area.coverage(radius, x, y) - inner.coverage(inner_radius, x, y)
            });
            assert!(fast.pixels() == slow.pixels());
        }
    }

    #[test]
    fn rounded_corners_are_cut() {
        let mut canvas = Canvas::new(20, 20);
        canvas.fill(0);
        canvas.round_rect(rect(0.0, 0.0, 20.0, 20.0), 8.0, 0xFFFFFF);
        let pixels = canvas.pixels();
        assert_eq!(pixels[0] & 0xFFFFFF, 0);
        assert_eq!(pixels[10 * 20 + 10] & 0xFFFFFF, 0xFFFFFF);
        assert_eq!(pixels[10] & 0xFFFFFF, 0xFFFFFF);
    }
}
