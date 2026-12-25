//! Fragen an Windows: Bildschirme, Fensterlage, Skalierung und ob Effekte hier überhaupt gehen.
use crate::{geometry::*, snap::Screen};
use std::{ffi::c_void, sync::OnceLock, time::Duration};
use windows::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, Dxgi::*, Gdi::*},
    System::{LibraryLoader::*, Performance::*, Power::*},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};
use windows::core::{Error, Interface, PCSTR, Result, s, w};

/// Warum es gerade keine Effekte gibt. `Display` liefert den deutschen Satz für die Oberfläche (Schlüssel für `tr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    ReducedMotion,
    Remote,
    EnergySaver,
    Hdr,
    OldWindows,
    /// Grafikkarte war ausgelastet, einige Minuten Pause
    Busy,
    /// Das zweite Mal ausgelastet, aus bis zum Neustart
    Overloaded,
    /// Die Ebene lässt sich nicht anlegen
    Graphics,
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Reason::ReducedMotion => "In Windows sind Animationseffekte ausgeschaltet.",
            Reason::Remote => "Über eine Fernverbindung gibt es keine Fenster-Effekte.",
            Reason::EnergySaver => "Im Energiesparmodus pausieren die Fenster-Effekte.",
            Reason::Hdr => "Mit HDR gibt es noch keine Fenster-Effekte.",
            Reason::OldWindows => "Fenster-Effekte brauchen Windows 11.",
            Reason::Busy => "Die Grafikkarte war ausgelastet. Die Fenster-Effekte pausieren ein paar Minuten.",
            Reason::Overloaded => "Die Grafikkarte ist zu stark ausgelastet. Die Fenster-Effekte bleiben bis zum Neustart von Velo aus.",
            Reason::Graphics => "Die Grafikkarte unterstützt die Fenster-Effekte nicht.",
        })
    }
}

/// Spricht auf diesem PC gerade etwas gegen Effekte?
pub fn obstacle() -> Option<Reason> {
    quick().or_else(|| hdr().then_some(Reason::Hdr))
}

/// Alles, was sich ohne die Grafikkarte beantworten lässt
pub(crate) fn quick() -> Option<Reason> {
    unsafe {
        if clock().is_none() {
            return Some(Reason::OldWindows);
        }
        if GetSystemMetrics(SM_REMOTESESSION) != 0 {
            return Some(Reason::Remote);
        }
        if !flag(SPI_GETCLIENTAREAANIMATION, true) {
            return Some(Reason::ReducedMotion);
        }
        let mut p = SYSTEM_POWER_STATUS::default();
        (GetSystemPowerStatus(&mut p).is_ok() && p.SystemStatusFlag == 1).then_some(Reason::EnergySaver)
    }
}

/// Läuft ein Bildschirm mit HDR? Das Foto vom Bildschirm hätte dort falsche Farben.
pub(crate) fn hdr() -> bool {
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return false };
        (0..).map_while(|i| f.EnumAdapters1(i).ok()).any(|a| {
            (0..).map_while(|j| a.EnumOutputs(j).ok()).any(|o| o.cast::<IDXGIOutput6>().and_then(|o| o.GetDesc1()).is_ok_and(|d| d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020))
        })
    }
}

fn flag(what: SYSTEM_PARAMETERS_INFO_ACTION, otherwise: bool) -> bool {
    let mut on = windows::core::BOOL::from(otherwise);
    unsafe {
        let _ = SystemParametersInfoW(what, 0, Some(&mut on as *mut _ as *mut c_void), Default::default());
    }
    on.as_bool()
}

/// Sekunden seit dem Start des PCs
pub fn now() -> f64 {
    static F: OnceLock<f64> = OnceLock::new();
    unsafe {
        let f = *F.get_or_init(|| {
            let mut f = 0;
            let _ = QueryPerformanceFrequency(&mut f);
            (f as f64).max(1.0)
        });
        let mut c = 0;
        let _ = QueryPerformanceCounter(&mut c);
        c as f64 / f
    }
}

type Clock = unsafe extern "system" fn(u32, *const HANDLE, u32) -> u32;
/// Bildtakt des Compositors, gibt es erst ab Windows 11. Fest eingebunden würde Velo unter Windows 10 gar nicht starten.
pub(crate) fn clock() -> Option<Clock> {
    static C: OnceLock<Option<Clock>> = OnceLock::new();
    *C.get_or_init(|| unsafe { import(w!("dcomp.dll"), s!("DCompositionWaitForCompositorClock")).map(|f| std::mem::transmute::<Import, Clock>(f)) })
}

type Import = unsafe extern "system" fn() -> isize;
unsafe fn import(dll: windows::core::PCWSTR, name: PCSTR) -> Option<Import> {
    unsafe { GetProcAddress(LoadLibraryExW(dll, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?, name) }
}

/// Von Windows an einen Rand gelegt (Win+Pfeil)?
fn arranged(h: HWND) -> bool {
    type F = unsafe extern "system" fn(HWND) -> i32;
    static A: OnceLock<Option<F>> = OnceLock::new();
    A.get_or_init(|| unsafe { import(w!("user32.dll"), s!("IsWindowArranged")).map(|f| std::mem::transmute::<Import, F>(f)) }).is_some_and(|f| unsafe { f(h) } != 0)
}

pub(crate) fn rect(r: RECT) -> Rect {
    Rect { x: r.left as f64, y: r.top as f64, w: (r.right - r.left) as f64, h: (r.bottom - r.top) as f64 }
}
pub(crate) fn raw(r: Rect) -> RECT {
    let r = r.round();
    RECT { left: r.x as i32, top: r.y as i32, right: (r.x + r.w) as i32, bottom: (r.y + r.h) as i32 }
}

pub(crate) fn attr<T>(h: HWND, a: DWMWINDOWATTRIBUTE, value: T) -> Result<()> {
    unsafe { DwmSetWindowAttribute(h, a, &value as *const T as *const c_void, size_of::<T>() as u32) }
}

/// Sichtbarer Rahmen des Fensters, ohne den unsichtbaren Griffrand von Windows
pub fn frame(h: HWND) -> Result<Rect> {
    let mut r = RECT::default();
    unsafe { DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut c_void, size_of::<RECT>() as u32)? };
    Ok(rect(r))
}
pub(crate) fn outer(h: HWND) -> Result<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r)? };
    Ok(rect(r))
}

/// Geschlossen, versteckt oder minimiert: Dann gibt es nichts zu zeigen.
pub(crate) fn check(h: HWND) -> Result<()> {
    if unsafe { IsWindow(Some(h)).as_bool() && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() } { Ok(()) } else { Err(ERROR_INVALID_WINDOW_HANDLE.into()) }
}

pub(crate) fn scale(h: HWND) -> f64 {
    match unsafe { GetDpiForWindow(h) } {
        0 => 1.0,
        d => d as f64 / 96.0,
    }
}
/// Dauer eines Bildes auf dem Bildschirm des Fensters. 0: unbekannt
pub(crate) fn period(h: HWND) -> Duration {
    unsafe {
        let mut i = MONITORINFOEXW::default();
        i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mut m = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        let known = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), (&raw mut i).cast()).as_bool()
            && EnumDisplaySettingsW(windows::core::PCWSTR(i.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut m).as_bool();
        // 0 und 1 heißen „Vorgabe der Hardware“
        if known && m.dmDisplayFrequency > 1 { Duration::from_secs(1) / m.dmDisplayFrequency } else { Duration::ZERO }
    }
}
fn scale_at(r: Rect) -> Option<f64> {
    let (mut x, mut y) = (0, 0);
    unsafe { GetDpiForMonitor(MonitorFromRect(&raw(r), MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut x, &mut y).ok()? };
    (x > 0).then_some(x as f64 / 96.0)
}

/// Lage und Größe aller Bildschirme zusammen
pub(crate) fn desktop() -> ((i32, i32), (u32, u32)) {
    let m = |i| unsafe { GetSystemMetrics(i) };
    ((m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN)), (m(SM_CXVIRTUALSCREEN).max(1) as u32, m(SM_CYVIRTUALSCREEN).max(1) as u32))
}

/// Soll Windows Fenster überhaupt andocken?
pub(crate) fn snapping() -> bool {
    flag(SPI_GETWINARRANGING, true)
}

/// Bildschirm unter dem Zeiger
pub(crate) fn screen(p: V) -> Option<Screen> {
    unsafe {
        let m = MonitorFromPoint(POINT { x: p.x as i32, y: p.y as i32 }, MONITOR_DEFAULTTONEAREST);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(m, &mut i).as_bool() || !rect(i.rcMonitor).contains(p) {
            return None;
        }
        let r = i.rcMonitor;
        let free = |x, y| MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL).is_invalid();
        let edge = [free(r.left - 1, p.y as i32), free(p.x as i32, r.top - 1), free(r.right, p.y as i32)];
        Some(Screen { full: rect(r), work: rect(i.rcWork), edge, scale: scale_at(rect(r)).unwrap_or(1.0) })
    }
}

/// Größe, die ein maximiertes oder angedocktes Fenster beim Losziehen wieder bekommt
pub(crate) fn free_size(h: HWND) -> Option<(f64, f64)> {
    unsafe {
        if !IsZoomed(h).as_bool() && !arranged(h) {
            return None;
        }
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        GetWindowPlacement(h, &mut p).ok()?;
        let r = rect(p.rcNormalPosition);
        (r.w > 0.0 && r.h > 0.0).then_some((r.w, r.h))
    }
}

/// Zielrechteck für den Bildschirm umrechnen, auf dem das Fenster landet. Der Punkt unter dem Zeiger bleibt dort.
pub(crate) fn for_screen(h: HWND, r: Rect, pointer: V) -> Rect {
    let k = scale_at(r).map_or(1.0, |s| s / scale(h));
    if (k - 1.0).abs() < 0.01 { r } else { r.resized(pointer, r.w * k, r.h * k).round() }
}

/// Setzt den sichtbaren Rahmen. Gibt zurück, wo das Fenster wirklich steht, denn Mindestgröße und Skalierung reden mit.
pub(crate) fn place(h: HWND, want: Rect) -> Result<Rect> {
    let want = want.round();
    let mut got = frame(h)?;
    // Beim Wechsel der Skalierung ändert Windows das Fenster nach dem Setzen noch einmal, dann ein zweites Mal
    for _ in 0..2 {
        let (o, f) = (outer(h)?, frame(h)?);
        let r = raw(Rect { x: want.x + o.x - f.x, y: want.y + o.y - f.y, w: want.w + o.w - f.w, h: want.h + o.h - f.h });
        unsafe { SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE)? };
        got = frame(h)?;
        if got == want {
            break;
        }
    }
    Ok(got)
}

/// Platz in der Mitte der Taskleiste, solange der Knopf von Velo nicht bekannt ist
pub(crate) fn taskbar(h: HWND) -> Rect {
    let bar = unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.and_then(outer).unwrap_or_else(|_| {
        let ((x, y), (w, h)) = desktop();
        Rect { x: x as f64, y: y as f64 + h as f64 - 48.0, w: w as f64, h: 48.0 }
    });
    let k = scale(h);
    let (w, hh) = (44.0 * k, (36.0 * k).min(bar.h.max(1.0)));
    Rect { x: bar.x + (bar.w - w) / 2.0, y: bar.y + (bar.h - hh) / 2.0, w, h: hh }
}

/// Anfang des Infobereichs, wenn das Symbol von Velo hinter dem Pfeil steckt
pub(crate) fn tray(h: HWND) -> Rect {
    let bar = taskbar(h);
    let area = unsafe { FindWindowW(w!("Shell_TrayWnd"), None).and_then(|b| FindWindowExW(Some(b), None, w!("TrayNotifyWnd"), None)) }.and_then(outer);
    area.ok().filter(|a| a.w > 0.0 && a.h > 0.0).map_or(bar, |a| Rect { x: a.x, w: bar.w.min(a.w), ..bar })
}

/// `Option` von Windows, in der nie nichts stehen dürfte
pub(crate) fn some<T>(o: Option<T>) -> Result<T> {
    o.ok_or_else(|| Error::from(E_POINTER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jeder_grund_hat_einen_eigenen_satz() {
        let all = [Reason::ReducedMotion, Reason::Remote, Reason::EnergySaver, Reason::Hdr, Reason::OldWindows, Reason::Busy, Reason::Overloaded, Reason::Graphics];
        let texts: std::collections::HashSet<_> = all.iter().map(|r| r.to_string()).collect();
        assert!(texts.len() == all.len() && texts.iter().all(|t| t.ends_with('.')));
    }

    #[test]
    fn die_abfragen_laufen_auf_diesem_pc() {
        println!("Hindernis: {:?}, Desktop {:?}, Schirm {:?}", obstacle(), desktop(), screen(v(10.0, 10.0)));
        assert!(clock().is_some());
        let p = period(HWND::default());
        println!("Bilddauer {p:?}");
        assert!(p < Duration::from_millis(50));
        assert!(!arranged(HWND::default()));
    }
}
