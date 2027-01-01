//! Рисование в памяти: сглаженные скруглённые фигуры и текст GDI. Никаких лишних DLL,
//! поэтому программа остаётся маленькой и запускается мгновенно.
use crate::config::{self, ThemeChoice};
use crate::win::registry_bytes;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;

/// Цвет 0xRRGGBB
pub type Color = u32;

/// Смесь: 0 — только `a`, 1 — только `b`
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
    pub card: Color,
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
        // Палитра Windows: 8 оттенков акцента от светлого к тёмному, по 4 байта RGBA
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
                card: 0x2B2B2B,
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
                card: 0xFCFCFC,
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
    /// Высота — в пикселях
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
}

impl Drop for Font {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(self.0) };
    }
}

/// Прямоугольник в пикселях: x, y, ширина, высота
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

    /// Насколько точка внутри скруглённого прямоугольника: 0 — снаружи, 1 — внутри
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

    /// Закрасить область `bounds` цветом с прозрачностью от `alpha(x, y)`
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

    pub fn round_rect(&mut self, r: Rect, radius: f32, color: Color) {
        self.blend(r, color, |x, y| r.coverage(radius, x, y));
    }

    /// Рамка толщиной `width` внутри прямоугольника
    pub fn round_frame(&mut self, r: Rect, radius: f32, width: f32, color: Color) {
        let inner = r.inset(width);
        let inner_radius = (radius - width).max(0.0);
        self.blend(r, color, |x, y| r.coverage(radius, x, y) - inner.coverage(inner_radius, x, y));
    }

    /// Буквы рисуются через ClearType на отдельном чёрном холсте, а три его цветных канала
    /// усредняются: края гладкие и без цветной каймы, которую видно под экранной лупой
    pub fn text(&mut self, text: &str, r: Rect, font: &Font, color: Color, format: DRAW_TEXT_FORMAT) {
        if text.is_empty() {
            return; // DrawText падает на пустой строке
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

    /// Готовая картинка для CreateIconIndirect; рисовать на холсте после этого уже нельзя
    pub fn finish(&mut self) -> HBITMAP {
        unsafe { SelectObject(self.dc, self.old) };
        self.bitmap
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

/// Ответ на WM_PAINT: отрисовать окно одним куском, без мерцания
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
