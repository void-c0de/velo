//! Foto des Fensters, so wie es auf dem Bildschirm steht, samt Acrylic
use crate::{geometry::Rect, system};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, Storage::Xps::*};
use windows::core::Result;

/// Speicherbild, in das GDI den Bildschirm kopiert. BGRA, Zeilen lückenlos von oben nach unten.
pub(crate) struct Photo {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    pub pixels: *const u8,
    pub w: u32,
    pub h: u32,
}

/// Bildschirm-DC, wird immer zurückgegeben
struct ScreenDc(HDC);
impl Drop for ScreenDc {
    fn drop(&mut self) {
        unsafe { ReleaseDC(None, self.0) };
    }
}

impl Photo {
    pub fn take(window: HWND, r: Rect) -> Result<Photo> {
        let at = system::raw(r);
        let (w, h) = (at.right - at.left, at.bottom - at.top);
        if w <= 0 || h <= 0 || w > 16384 || h > 16384 {
            return Err(E_INVALIDARG.into());
        }
        unsafe {
            let screen = ScreenDc(GetDC(None));
            let dc = CreateCompatibleDC(Some(screen.0));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() },
                ..Default::default()
            };
            let mut pixels = std::ptr::null_mut();
            let bmp = match CreateDIBSection(Some(screen.0), &info, DIB_RGB_COLORS, &mut pixels, None, 0) {
                Ok(b) => b,
                Err(e) => {
                    let _ = DeleteDC(dc);
                    return Err(e);
                }
            };
            let old = SelectObject(dc, bmp.into());
            let p = Photo { dc, bmp, old, pixels: pixels as *const u8, w: w as u32, h: h as u32 };
            if !whole(at) {
                // Was über den Rand ragt, steht nicht auf dem Bildschirm. Das malt das Fenster selbst, nur ohne Acrylic.
                let o = system::outer(window)?;
                let _ = SetViewportOrgEx(dc, (o.x - r.x) as i32, (o.y - r.y) as i32, None);
                let _ = PrintWindow(window, dc, PRINT_WINDOW_FLAGS(2)); // PW_RENDERFULLCONTENT
                let _ = SetViewportOrgEx(dc, 0, 0, None);
            }
            for m in monitors() {
                let mut part = RECT::default();
                if IntersectRect(&mut part, &m, &at).as_bool() {
                    BitBlt(dc, part.left - at.left, part.top - at.top, part.right - part.left, part.bottom - part.top, Some(screen.0), part.left, part.top, SRCCOPY)?;
                }
            }
            let _ = GdiFlush();
            Ok(p)
        }
    }
}

impl Drop for Photo {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

fn monitors() -> Vec<RECT> {
    unsafe extern "system" fn add(_: HMONITOR, _: HDC, r: *mut RECT, list: LPARAM) -> windows::core::BOOL {
        unsafe {
            if let (Some(r), Some(list)) = (r.as_ref(), (list.0 as *mut Vec<RECT>).as_mut()) {
                list.push(*r);
            }
        }
        true.into()
    }
    let mut list: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut list as *mut _ as isize));
    }
    list
}

/// Liegt das Rechteck ganz auf den Bildschirmen? Sie überlappen sich nie, also zählen die Flächen.
fn whole(r: RECT) -> bool {
    let area = |r: RECT| (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
    let seen: i64 = monitors()
        .iter()
        .map(|m| {
            let mut part = RECT::default();
            if unsafe { IntersectRect(&mut part, m, &r) }.as_bool() { area(part) } else { 0 }
        })
        .sum();
    seen >= area(r)
}
