//! A live picture of another window. Windows itself (DWM) draws it over our window: nothing has
//! to be captured or refreshed, only the place and the opacity can be changed.
use crate::paint::{rect, Rect};
use std::ffi::c_void;
use windows::Win32::Foundation::{BOOL, HWND, RECT, SIZE};
use windows::Win32::Graphics::Dwm::*;

pub struct Picture {
    target: HWND,
    source: HWND,
    id: isize,
}

impl Picture {
    /// The picture is invisible until it is placed
    pub fn new(target: HWND, source: HWND) -> Option<Picture> {
        let id = unsafe { DwmRegisterThumbnail(target, source) }.ok()?;
        Some(Picture { target, source, id })
    }

    /// Put the picture above the others: they lie in the order of creation, so create it again
    pub fn raise(&mut self) {
        if let Some(new) = Picture::new(self.target, self.source) {
            *self = new;
        }
    }

    /// Width to height
    pub fn aspect(&self) -> f32 {
        let size = unsafe { DwmQueryThumbnailSourceSize(self.id) }.unwrap_or(SIZE { cx: 16, cy: 9 });
        size.cx.max(1) as f32 / size.cy.max(1) as f32
    }

    /// Show only a part of the window
    pub fn crop(&self, part: RECT) {
        let source = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_RECTSOURCE, rcSource: part, ..Default::default() };
        let _ = unsafe { DwmUpdateThumbnailProperties(self.id, &source) };
    }

    /// `opacity` — from 0 (invisible) to 1
    pub fn place(&self, area: Rect, opacity: f32) {
        let px = |value: f32| value.round() as i32;
        let opacity = (opacity * 255.0).round() as u8;
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
            rcDestination: RECT {
                left: px(area.x),
                top: px(area.y),
                right: px(area.x + area.w),
                bottom: px(area.y + area.h),
            },
            opacity,
            fVisible: BOOL::from(opacity > 0),
            ..Default::default()
        };
        let _ = unsafe { DwmUpdateThumbnailProperties(self.id, &properties) };
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        let _ = unsafe { DwmUnregisterThumbnail(self.id) };
    }
}

/// Visible borders of a window on the screen, without the invisible margins used for resizing.
/// The picture shows exactly the same area
pub fn bounds(hwnd: HWND) -> RECT {
    let mut area = RECT::default();
    let out = &mut area as *mut RECT as *mut c_void;
    let _ = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, out, size_of::<RECT>() as u32) };
    area
}

/// A window hidden this way is drawn as usual, but it is not on the screen
pub fn set_cloaked(hwnd: HWND, on: bool) {
    let on = BOOL::from(on);
    let value = &on as *const BOOL as *const c_void;
    let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, value, size_of::<BOOL>() as u32) };
}

/// A rectangle of the screen relative to the part that starts at `origin`
pub fn relative(area: RECT, origin: (i32, i32)) -> Rect {
    rect(
        (area.left - origin.0) as f32,
        (area.top - origin.1) as f32,
        (area.right - area.left) as f32,
        (area.bottom - area.top) as f32,
    )
}
