//! Плавное движение: сколько прошло и когда рисовать следующий кадр.
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Окну обзора: пора рисовать кадр
pub const WM_FRAME: u32 = WM_APP;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// стол сжимается со всего экрана на своё место в сетке
    Open(u32),
    /// стол вырастает из сетки на весь экран
    Leave(u32),
    /// окна переезжают внутри сетки
    Move,
}

pub struct Motion {
    pub phase: Phase,
    start: Instant,
    length: Duration,
    running: Arc<AtomicBool>,
}

impl Motion {
    pub fn new(hwnd: HWND, phase: Phase) -> Motion {
        let length = match phase {
            _ if !is_wanted() => 0,
            Phase::Open(_) => 220,
            Phase::Leave(_) | Phase::Move => 180,
        };
        let running = Arc::new(AtomicBool::new(length > 0));
        let (flag, target) = (running.clone(), hwnd.0 as isize);
        if length > 0 {
            // кадры идут в такт с экраном, а главный поток между ними свободен для клавиш
            std::thread::spawn(move || unsafe {
                while flag.load(Ordering::Relaxed) {
                    if DwmFlush().is_err() {
                        std::thread::sleep(Duration::from_millis(8));
                    }
                    let _ = PostMessageW(HWND(target as *mut c_void), WM_FRAME, WPARAM(0), LPARAM(0));
                }
            });
        }
        Motion { phase, start: Instant::now(), length: Duration::from_millis(length), running }
    }

    /// От 0 до 1: быстро в начале, мягко в конце
    pub fn progress(&self) -> f32 {
        if self.length.is_zero() {
            return 1.0;
        }
        let time = (self.start.elapsed().as_secs_f32() / self.length.as_secs_f32()).min(1.0);
        1.0 - (1.0 - time).powi(3)
    }
}

impl Drop for Motion {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

/// «Эффекты анимации» в настройках Windows
fn is_wanted() -> bool {
    let mut on = BOOL::from(true);
    let out = &mut on as *mut BOOL as *mut c_void;
    let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(out), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    on.as_bool()
}
