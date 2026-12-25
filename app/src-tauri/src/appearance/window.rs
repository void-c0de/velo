//! Fensterform bei Windows (DWM).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_DONOTROUND, DWMWCP_ROUND,
    DWMWCP_ROUNDSMALL, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
};

use super::{Corner, Shape};

/// `WebviewWindow::hwnd` wartet auf den Haupt-Thread, deshalb wird es einmal gemerkt.
static HANDLE: AtomicIsize = AtomicIsize::new(0);
static ROUNDS: OnceLock<bool> = OnceLock::new();

fn set(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: u32) -> bool {
    unsafe { DwmSetWindowAttribute(hwnd, attribute, (&raw const value).cast(), size_of::<u32>() as u32) }.is_ok()
}

pub fn remember(w: &tauri::WebviewWindow) {
    if let Ok(hwnd) = w.hwnd() {
        HANDLE.store(hwnd.0 as isize, Relaxed);
        // Windows 10 kennt das Attribut nicht und lehnt es ab
        ROUNDS.get_or_init(|| set(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT.0 as u32));
    }
}

pub fn handle() -> HWND {
    HWND(HANDLE.load(Relaxed) as _)
}

pub fn windows_rounds() -> bool {
    ROUNDS.get().copied().unwrap_or(false)
}

pub fn shape(w: &tauri::WebviewWindow, shape: Shape) {
    let Ok(hwnd) = w.hwnd() else { return };
    let corner = match shape.corner {
        Corner::Square => DWMWCP_DONOTROUND,
        Corner::Small => DWMWCP_ROUNDSMALL,
        Corner::Round => DWMWCP_ROUND,
    };
    set(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, corner.0 as u32);
    set(hwnd, DWMWA_BORDER_COLOR, if shape.shadow { DWMWA_COLOR_DEFAULT } else { DWMWA_COLOR_NONE });
}

#[cfg(test)]
pub fn is_dark(w: &tauri::WebviewWindow) -> bool {
    use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmGetWindowAttribute};
    let mut dark = 0u32;
    unsafe { DwmGetWindowAttribute(w.hwnd().unwrap(), DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw mut dark).cast(), 4) }.unwrap();
    dark != 0
}
