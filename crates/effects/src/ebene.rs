//! Durchklickbare Ebene ueber allen Fenstern. Spielt Wackeln und Flaschengeist fuer ein echtes Fenster ab.
use crate::{geist, netz, physik::*, zeichner::*};
use std::{ffi::c_void, sync::{Arc, OnceLock, atomic::{AtomicU64, Ordering::Relaxed}, mpsc}, time::{Duration, Instant}};
use windows::Win32::{
    Foundation::*,
    Graphics::{Direct3D11::*, DirectComposition::*, Dwm::*, Dxgi::Common::*, Dxgi::*, Gdi::*},
    System::{LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW}, Performance::*, Threading::*},
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use windows::core::{HRESULT, Interface, Result, s, w};

pub fn jetzt() -> f64 {
    static F: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    unsafe {
        let f = *F.get_or_init(|| {
            let mut f = 0;
            let _ = QueryPerformanceFrequency(&mut f);
            f as f64
        });
        let mut c = 0;
        let _ = QueryPerformanceCounter(&mut c);
        c as f64 / f
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Zeiger {
    pub ort: V,
    pub gedrueckt: bool,
}

/// Der echte Mauszeiger. In der Demo nie benutzt, dort kommt der Weg aus einer Funktion.
pub fn echter_zeiger() -> Zeiger {
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // GetAsyncKeyState fragt die echte Taste, nicht die vertauschte
        let taste = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        Zeiger { ort: v(p.x as f64, p.y as f64), gedrueckt: GetAsyncKeyState(taste.0 as i32) < 0 }
    }
}

/// Was beim Loslassen mit dem Fenster passiert
#[derive(Clone, Copy, Debug)]
pub enum Ende {
    Hier,
    Platz(Rechteck),
    Maximieren(Rechteck),
}

#[derive(Default, Debug, Clone)]
pub struct Bericht {
    /// Zeitpunkte (Sekunden, QPC)
    pub start: f64,
    pub fotografiert: f64,
    pub hochgeladen: f64,
    pub gezeichnet: f64,
    pub sichtbar: f64,
    pub getarnt: f64,
    pub losgelassen: f64,
    pub enttarnt: f64,
    pub fertig: f64,
    /// Abstaende zwischen den Bildern in ms
    pub bilder: Vec<f64>,
    /// Rechen- und Zeichenaufwand je Bild auf der CPU in ms
    pub aufwand: Vec<f64>,
    /// Laut DXGI: gezeigte Bilder und dabei vergangene Bildschirmtakte
    pub gezeigt: u32,
    pub takte: u32,
}

struct Kette {
    sc: IDXGISwapChain2,
    warte: HANDLE,
    rtv: ID3D11RenderTargetView,
}
impl Drop for Kette {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.warte);
        }
    }
}

pub struct Ebene {
    hwnd: HWND,
    /// Unsichtbares Fenster, das Klicks auf das noch schwingende Fenster auffaengt
    fang: HWND,
    pub z: Zeichner,
    fabrik: IDXGIFactory2,
    dcomp: IDCompositionDevice,
    _ziel: IDCompositionTarget,
    visual: IDCompositionVisual,
    kette: Option<Kette>,
    ort: (i32, i32),
    gr: (u32, u32),
    ecken: Vec<netz::Ecke>,
    /// Bild des Fensters in der Taskleiste, fuer den Rueckweg
    flasche: Option<(Bild, Rechteck, f64)>,
    pub werte: Werte,
    /// Test: im Fangfenster geklickt
    pub geklickt: bool,
    /// Hat das echte Fenster selbst runde Ecken und Schatten? Sonst wachsen beide zu Beginn weich.
    pub form_echt: bool,
    form_seit: f64,
    /// Lebenszeichen fuer den Waechter, zaehlt je Bild
    puls: Arc<AtomicU64>,
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                SetWindowLongPtrW(h, GWLP_USERDATA, 1);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

fn attr<T>(h: HWND, a: DWMWINDOWATTRIBUTE, w: T) -> Result<()> {
    unsafe { DwmSetWindowAttribute(h, a, &w as *const T as *const c_void, size_of::<T>() as u32) }
}
pub fn tarnen(h: HWND, an: bool) -> Result<()> {
    attr(h, DWMWA_CLOAK, an as i32)
}

/// Solange es diesen Wert gibt, ist das echte Fenster unsichtbar. Wer ihn verliert (Fehler, Panik), deckt es wieder auf.
/// Haengt der Effekt-Thread (Oberflaeche antwortet nicht, Grafiktreiber steht), tut das ein Waechter nach 1,5 s.
struct Tarnung {
    h: HWND,
    _ende: mpsc::Sender<()>,
}
impl Tarnung {
    fn neu(h: HWND, ebene: [HWND; 2], puls: &Arc<AtomicU64>) -> Result<Self> {
        let (_ende, rx) = mpsc::channel::<()>();
        let (roh, ebene, puls) = (h.0 as isize, ebene.map(|h| h.0 as isize), puls.clone());
        std::thread::Builder::new().name("effekt-waechter".into()).spawn(move || {
            let (mut alt, mut seit) = (puls.load(Relaxed), Instant::now());
            while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(Duration::from_millis(250)) {
                let p = puls.load(Relaxed);
                if p != alt {
                    (alt, seit) = (p, Instant::now());
                } else if seit.elapsed() > Duration::from_millis(1500) {
                    let _ = tarnen(HWND(roh as _), false);
                    // ShowWindow wuerde auf den haengenden Thread warten, Tarnen nicht
                    for e in ebene {
                        let _ = tarnen(HWND(e as _), true);
                    }
                    break;
                }
            }
        }).map_err(|e| windows::core::Error::from(HRESULT::from_win32(e.raw_os_error().unwrap_or(8) as u32)))?;
        // Erst der Waechter, dann tarnen
        let t = Tarnung { h, _ende };
        tarnen(h, true)?;
        Ok(t)
    }
}
impl Drop for Tarnung {
    fn drop(&mut self) {
        let _ = tarnen(self.h, false);
    }
}

/// Blendet Ebene und Fangfenster aus, egal wie der Effekt endet
struct Vorhang([HWND; 2]);
impl Drop for Vorhang {
    fn drop(&mut self) {
        for h in self.0 {
            unsafe {
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
    }
}

/// Keine eigene Animation von Windows beim Minimieren und Wiederherstellen
struct OhneUebergang(HWND);
impl OhneUebergang {
    fn neu(h: HWND) -> Result<Self> {
        attr(h, DWMWA_TRANSITIONS_FORCEDISABLED, 1i32)?;
        Ok(OhneUebergang(h))
    }
}
impl Drop for OhneUebergang {
    fn drop(&mut self) {
        let _ = attr(self.0, DWMWA_TRANSITIONS_FORCEDISABLED, 0i32);
    }
}

/// Geschlossen oder anderswo minimiert: Dann gibt es nichts mehr zu zeigen
fn pruefen(h: HWND) -> Result<()> {
    if unsafe { IsWindow(Some(h)).as_bool() && !IsIconic(h).as_bool() } { Ok(()) } else { Err(ERROR_INVALID_WINDOW_HANDLE.into()) }
}

/// Lage und Groesse aller Bildschirme zusammen
fn schirme() -> ((i32, i32), (u32, u32)) {
    unsafe {
        ((GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN)), (GetSystemMetrics(SM_CXVIRTUALSCREEN) as u32, GetSystemMetrics(SM_CYVIRTUALSCREEN) as u32))
    }
}

type Uhr = unsafe extern "system" fn(u32, *const HANDLE, u32) -> u32;
/// Gibt es erst ab Windows 11. Fest eingebunden wuerde das ganze Programm unter Windows 10 nicht starten.
fn uhr() -> Option<Uhr> {
    static U: OnceLock<Option<Uhr>> = OnceLock::new();
    *U.get_or_init(|| unsafe {
        let f = GetProcAddress(LoadLibraryW(w!("dcomp.dll")).ok()?, s!("DCompositionWaitForCompositorClock"))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, Uhr>(f))
    })
}

/// Sichtbarer Rahmen des Fensters (ohne den unsichtbaren Griffrand von Windows)
pub fn rahmen(h: HWND) -> Result<RECT> {
    let mut r = RECT::default();
    unsafe { DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut c_void, size_of::<RECT>() as u32)? };
    Ok(r)
}
fn eck(r: RECT) -> Rechteck {
    Rechteck { x: r.left as f64, y: r.top as f64, b: (r.right - r.left) as f64, h: (r.bottom - r.top) as f64 }
}

/// Speicherbild, in das GDI den Bildschirm kopiert
struct Foto {
    dc: HDC,
    bmp: HBITMAP,
    alt: HGDIOBJ,
    pixel: *const u8,
    b: i32,
    h: i32,
}
impl Foto {
    fn neu(r: RECT) -> Result<Foto> {
        unsafe {
            let (b, h) = (r.right - r.left, r.bottom - r.top);
            let schirm = GetDC(None);
            let dc = CreateCompatibleDC(Some(schirm));
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: b, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() },
                ..Default::default()
            };
            let mut pixel = std::ptr::null_mut();
            let bmp = match CreateDIBSection(Some(schirm), &bi, DIB_RGB_COLORS, &mut pixel, None, 0) {
                Ok(b) => b,
                Err(e) => {
                    let _ = DeleteDC(dc);
                    ReleaseDC(None, schirm);
                    return Err(e);
                }
            };
            let alt = SelectObject(dc, bmp.into());
            let t = jetzt();
            let ok = BitBlt(dc, 0, 0, b, h, Some(schirm), r.left, r.top, SRCCOPY);
            let _ = GdiFlush();
            if std::env::var("LAUT").is_ok() { println!("   BitBlt allein {:.1} ms", (jetzt() - t) * 1000.0); }
            ReleaseDC(None, schirm);
            let f = Foto { dc, bmp, alt, pixel: pixel as *const u8, b, h };
            ok?;
            Ok(f)
        }
    }
}
impl Drop for Foto {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.alt);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Auf die Swapchain warten statt auf die Uhr des Compositors: ohne diese Uhr oder zum Vergleichen mit TAKT=signal
fn signal() -> bool {
    static S: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("TAKT").is_ok_and(|t| t == "signal") || uhr().is_none())
}

const SCHATTEN: f32 = 0.42;

impl Ebene {
    /// Muss in dem Thread laufen, der danach auch abspielt.
    pub fn neu(bei: POINT) -> Result<Self> {
        unsafe {
            let hi = GetModuleHandleW(None)?;
            let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: w!("VeloEffektEbene"), hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
            RegisterClassW(&wc);
            let (ort, gr) = schirme();
            let grund = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let fenster = |ex, r: (i32, i32, i32, i32)| CreateWindowExW(ex, w!("VeloEffektEbene"), w!(""), WS_POPUP, r.0, r.1, r.2, r.3, None, None, Some(hi.into()), None);
            let hwnd = fenster(grund | WS_EX_LAYERED | WS_EX_TRANSPARENT, (ort.0, ort.1, gr.0 as i32, gr.1 as i32))?;
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
            let fang = fenster(grund, (0, 0, 10, 10))?;
            for h in [hwnd, fang] {
                // ohne das blendet Windows die Ebene weich ein
                attr(h, DWMWA_TRANSITIONS_FORCEDISABLED, 1i32)?;
                attr(h, DWMWA_EXCLUDED_FROM_PEEK, 1i32)?;
            }
            let fabrik: IDXGIFactory2 = CreateDXGIFactory1()?;
            let z = Zeichner::neu(adapter_bei(&fabrik, bei)?)?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&z.dev.cast::<IDXGIDevice>()?)?;
            let _ziel = dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = dcomp.CreateVisual()?;
            _ziel.SetRoot(&visual)?;
            dcomp.Commit()?;
            Ok(Ebene { hwnd, fang, z, fabrik, dcomp, _ziel, visual, kette: None, ort, gr, ecken: Vec::new(), flasche: None, werte: Werte::default(), geklickt: false, form_echt: false, form_seit: 0.0, puls: Arc::default() })
        }
    }

    /// Bildpuffer anlegen. Kostet Grafikspeicher, deshalb erst beim Druecken der Maustaste.
    pub fn bereitmachen(&mut self) -> Result<()> {
        let neu = schirme();
        if neu != (self.ort, self.gr) {
            // Bildschirm dazu, weg oder andere Aufloesung
            self.freigeben()?;
            (self.ort, self.gr) = neu;
            unsafe { SetWindowPos(self.hwnd, None, self.ort.0, self.ort.1, self.gr.0 as i32, self.gr.1 as i32, SWP_NOZORDER | SWP_NOACTIVATE)? };
        }
        if self.kette.is_some() {
            return Ok(());
        }
        unsafe {
            let d = DXGI_SWAP_CHAIN_DESC1 {
                Width: self.gr.0,
                Height: self.gr.1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
                ..Default::default()
            };
            let sc: IDXGISwapChain2 = self.fabrik.CreateSwapChainForComposition(&self.z.dev, &d, None)?.cast()?;
            sc.SetMaximumFrameLatency(1)?;
            let warte = sc.GetFrameLatencyWaitableObject();
            let t: ID3D11Texture2D = sc.GetBuffer(0)?;
            let mut rtv = None;
            self.z.dev.CreateRenderTargetView(&t, None, Some(&mut rtv))?;
            self.visual.SetContent(&sc)?;
            self.dcomp.Commit()?;
            self.kette = Some(Kette { sc, warte, rtv: rtv.unwrap() });
        }
        Ok(())
    }

    /// Bildpuffer wieder freigeben (nach ein paar Sekunden Ruhe)
    pub fn freigeben(&mut self) -> Result<()> {
        unsafe {
            self.visual.SetContent(None)?;
            self.dcomp.Commit()?;
            self.dcomp.WaitForCommitCompletion()?;
            self.z.ctx.ClearState();
            self.kette = None;
            self.z.ctx.Flush();
            self.z.dev.cast::<IDXGIDevice3>()?.Trim();
        }
        Ok(())
    }

    fn malen(&self, bild: Option<&Bild>, deckkraft: f64, schatten: f64, skala: f64) -> Result<()> {
        let k = self.kette.as_ref().unwrap();
        let form = if self.form_echt { 1.0 } else { ((jetzt() - self.form_seit) / 0.12).clamp(0.0, 1.0) };
        let blick = Blick { radius: (8.0 * skala * form) as f32, deckkraft: deckkraft as f32, schatten: SCHATTEN * (schatten * form) as f32, skala: skala as f32 };
        let t = jetzt();
        self.z.zeichnen(&k.rtv, self.ort, self.gr, Some([0.0; 4]), bild, &self.ecken, blick)?;
        let t1 = jetzt();
        let r = unsafe { k.sc.Present(if signal() { 1 } else { 0 }, DXGI_PRESENT(0)).ok() };
        if std::env::var_os("LAUT").is_some() && jetzt() - t > 0.006 {
            println!("   langsam bei {:.3}: zeichnen {:.1} ms, Present {:.1} ms", t % 100.0, (t1 - t) * 1000.0, (jetzt() - t1) * 1000.0);
        }
        r
    }

    /// Auf den naechsten Bildtakt warten und nebenbei eigene Nachrichten abarbeiten
    fn takt(&mut self) {
        self.puls.fetch_add(1, Relaxed);
        unsafe {
            match uhr() {
                Some(u) if !signal() => {
                    if u(0, std::ptr::null(), 100) == WAIT_FAILED.0 {
                        std::thread::sleep(Duration::from_millis(4));
                    }
                    // Nie Bilder anstauen: Unter Last liefe der Schirm sonst der Rechnung hinterher
                    WaitForSingleObject(self.kette.as_ref().unwrap().warte, 100);
                }
                _ => {
                    WaitForSingleObject(self.kette.as_ref().unwrap().warte, 100);
                }
            }
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
            if GetWindowLongPtrW(self.fang, GWLP_USERDATA) != 0 {
                SetWindowLongPtrW(self.fang, GWLP_USERDATA, 0);
                self.geklickt = true;
            }
        }
    }

    /// Warten, bis das zuletzt gezeigte Bild gerechnet UND auf dem Schirm ist. DwmFlush allein genuegt nicht:
    /// Bei ausgelasteter Grafikkarte waeren sonst Ebene und echtes Fenster gleichzeitig zu sehen.
    fn angekommen(&self) -> Result<()> {
        unsafe {
            let mut q = None;
            self.z.dev.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut q))?;
            let q = q.unwrap();
            self.z.ctx.End(&q);
            self.z.ctx.Flush();
            let t = jetzt();
            let mut fertig = 0i32;
            while jetzt() - t < 1.0 {
                self.z.ctx.GetData(&q, Some(&mut fertig as *mut _ as *mut c_void), 4, 0)?;
                if fertig != 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            for _ in 0..2 {
                let _ = DwmFlush();
            }
        }
        Ok(())
    }

    fn statistik(&self) -> (u32, u32) {
        let mut s = DXGI_FRAME_STATISTICS::default();
        unsafe {
            let _ = self.kette.as_ref().unwrap().sc.GetFrameStatistics(&mut s);
        }
        (s.PresentCount, s.PresentRefreshCount)
    }

    fn zeigen(&self) {
        unsafe {
            // Der Waechter kann beide beim letzten Mal getarnt haben
            for h in [self.hwnd, self.fang] {
                let _ = tarnen(h, false);
            }
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    /// Echtes Fenster unter der deckungsgleichen Ebene aufdecken, dann die Ebene ausblenden.
    /// So springt auch der Acrylic-Hintergrund nicht, der am neuen Ort anders aussieht.
    fn uebergeben(&mut self, tarnung: Tarnung, bild: &Bild, skala: f64, b: &mut Bericht) -> Result<()> {
        self.malen(Some(bild), 1.0, 1.0, skala)?;
        self.takt();
        self.angekommen()?;
        unsafe {
            drop(tarnung);
            b.enttarnt = jetzt();
            // Zeit, bis das Fenster samt Acrylic fertig zusammengesetzt ist
            for _ in 0..3 {
                self.malen(Some(bild), 1.0, 1.0, skala)?;
                self.takt();
                let _ = DwmFlush();
            }
            // Ab hier nimmt das echte Fenster Klicks selbst an
            let _ = ShowWindow(self.fang, SW_HIDE);
            let t0 = jetzt();
            loop {
                let f = ((jetzt() - t0) / 0.16).min(1.0);
                self.malen(Some(bild), 1.0 - f * f * (3.0 - 2.0 * f), 1.0, skala)?;
                self.takt();
                if f >= 1.0 {
                    break;
                }
            }
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        b.fertig = jetzt();
        Ok(())
    }

    /// Fenster fotografieren, deckungsgleich in der Ebene zeigen, dann das echte tarnen.
    fn uebernehmen(&mut self, h: HWND, skala: f64, b: &mut Bericht) -> Result<(Bild, Rechteck, Tarnung)> {
        pruefen(h)?;
        let r = rahmen(h)?;
        let foto = Foto::neu(r)?;
        b.fotografiert = jetzt();
        let bild = self.z.bild(foto.pixel, foto.b as u32, foto.h as u32)?;
        b.hochgeladen = jetzt();
        self.bereitmachen()?;
        self.form_seit = jetzt() + 1e9;
        let r = eck(r);
        netz::gelee(&mut self.ecken, &Gelee::neu(r, self.werte), r.b, r.h, netz::RAND * skala);
        self.malen(Some(&bild), 1.0, 0.0, skala)?;
        b.gezeichnet = jetzt();
        self.zeigen();
        self.takt();
        // Erst tarnen, wenn die Ebene sicher auf dem Schirm ist. Bis dahin ist beides gleich, also kein Flackern.
        self.angekommen()?;
        b.sichtbar = jetzt();
        // Schatten uebernehmen und im selben Zug tarnen
        self.form_seit = jetzt();
        self.malen(Some(&bild), 1.0, 1.0, skala)?;
        let tarnung = Tarnung::neu(h, [self.hwnd, self.fang], &self.puls)?;
        b.getarnt = jetzt();
        Ok((bild, r, tarnung))
    }

    /// Gibt zurueck, wo es wirklich steht: Mindestgroesse und Skalierung des anderen Bildschirms reden mit.
    fn setzen(&self, h: HWND, ziel: Rechteck) -> Result<Rechteck> {
        unsafe {
            // Unterschied zwischen Fensterrechteck und sichtbarem Rahmen beruecksichtigen
            let (mut w, r) = (RECT::default(), rahmen(h)?);
            GetWindowRect(h, &mut w)?;
            let (x, y) = (ziel.x.round() as i32, ziel.y.round() as i32);
            let (b, hh) = (ziel.b.round() as i32, ziel.h.round() as i32);
            SetWindowPos(h, None, x + w.left - r.left, y + w.top - r.top, b + (w.right - w.left) - (r.right - r.left), hh + (w.bottom - w.top) - (r.bottom - r.top), SWP_NOZORDER | SWP_NOACTIVATE)?;
        }
        Ok(eck(rahmen(h)?))
    }

    /// Ziehen mit Wackeln. Kehrt zurueck, wenn das Fenster wieder echt ist.
    pub fn ziehen(&mut self, h: HWND, zeiger: &mut dyn FnMut() -> Zeiger, ende: &dyn Fn(V, Rechteck) -> Ende) -> Result<Bericht> {
        let mut b = Bericht { start: jetzt(), ..Default::default() };
        if std::env::var_os("LAUT").is_some() { println!("   Beginn {:.3}", b.start % 100.0); }
        let skala = unsafe { GetDpiForWindow(h) } as f64 / 96.0;
        let rand = netz::RAND * skala;
        let z0 = zeiger();
        // Reihenfolge zaehlt: Bei einem Fehler erscheint erst das echte Fenster, dann verschwindet die Ebene
        let _vorhang = Vorhang([self.hwnd, self.fang]);
        let (bild, r, tarnung) = self.uebernehmen(h, skala, &mut b)?;
        self.wackeln(h, zeiger, ende, z0, &bild, r, rand, skala, &mut b)?;
        self.uebergeben(tarnung, &bild, skala, &mut b)?;
        Ok(b)
    }

    #[allow(clippy::too_many_arguments)]
    fn wackeln(&mut self, h: HWND, zeiger: &mut dyn FnMut() -> Zeiger, ende: &dyn Fn(V, Rechteck) -> Ende, z0: Zeiger, bild: &Bild, r: Rechteck, rand: f64, skala: f64, b: &mut Bericht) -> Result<()> {
        let mut g = Gelee::neu(r, self.werte);
        g.greifen(z0.ort);
        self.takt();
        let (mut t, s0) = (jetzt(), self.statistik());
        let bild_malen = |s: &mut Self, g: &Gelee, t: &mut f64, b: &mut Bericht| -> Result<()> {
            netz::gelee(&mut s.ecken, g, r.b, r.h, rand);
            s.malen(Some(bild), 1.0, 1.0, skala)?;
            b.aufwand.push((jetzt() - *t) * 1000.0);
            s.takt();
            let n = jetzt();
            b.bilder.push((n - *t) * 1000.0);
            *t = n;
            Ok(())
        };
        // Waehrend der Vorbereitung ist der Zeiger weitergewandert. Das holt das Fenster weich auf statt mit einem Ruck.
        let mut rueckstand = None;
        let anfang = t;
        let ort = loop {
            pruefen(h)?;
            let z = zeiger();
            if !z.gedrueckt {
                // Weg seit der letzten Abfrage und noch nicht aufgeholter Rueckstand gehoeren dazu
                g.weiter(b.bilder.last().copied().unwrap_or(4.0) / 1000.0, z.ort);
                break z.ort;
            }
            let weg = *rueckstand.get_or_insert(z.ort - z0.ort);
            let f = ((jetzt() - anfang) / 0.09).min(1.0);
            let ort = z.ort - weg * (1.0 - f * f * (3.0 - 2.0 * f));
            let dt = b.bilder.last().copied().unwrap_or(4.0) / 1000.0;
            g.weiter(dt, ort);
            bild_malen(self, &g, &mut t, b)?;
        };
        b.losgelassen = jetzt();
        let jetzt_ist = g.ziel();
        let mut ziel = Rechteck { x: jetzt_ist.x.round(), y: jetzt_ist.y.round(), ..jetzt_ist };
        // Das getarnte Fenster sofort an sein Ziel, dann hat die WebView waehrend des Ausschwingens Zeit
        match ende(ort, ziel) {
            Ende::Hier => ziel = self.setzen(h, ziel)?,
            Ende::Platz(p) => ziel = self.setzen(h, p)?,
            Ende::Maximieren(_) => {
                unsafe {
                    let _ = ShowWindow(h, SW_MAXIMIZE);
                }
                ziel = eck(rahmen(h)?);
            }
        }
        let fangen = |s: &Self, z: Rechteck| unsafe {
            let _ = SetWindowPos(s.fang, Some(HWND_TOPMOST), z.x as i32, z.y as i32, z.b as i32, z.h as i32, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        };
        fangen(self, ziel);
        self.geklickt = false;
        g.loslassen(ziel);
        let (mut los, mut nachgefasst) = (jetzt(), 0);
        loop {
            pruefen(h)?;
            if g.ruhig() {
                // Hat das Fenster seine Groesse erst spaeter geaendert, schwingt das Gelee noch dorthin
                let ist = eck(rahmen(h)?);
                if ist == ziel || nachgefasst == 3 {
                    break;
                }
                nachgefasst += 1;
                ziel = ist;
                fangen(self, ziel);
                g.loslassen(ziel);
                los = jetzt();
            }
            let dt = b.bilder.last().copied().unwrap_or(4.0) / 1000.0;
            g.weiter(dt, V::default());
            // Klick ins schwingende Fenster oder zu lange: zuegig zur Ruhe bringen
            if self.geklickt || jetzt() - los > 1.4 {
                g.beruhigen(1.0 - (-dt * 40.0).exp());
            }
            bild_malen(self, &g, &mut t, b)?;
        }
        g.beruhigen(1.0);
        netz::gelee(&mut self.ecken, &g, r.b, r.h, rand);
        let s1 = self.statistik();
        b.gezeigt = s1.0.wrapping_sub(s0.0);
        b.takte = s1.1.wrapping_sub(s0.1);
        Ok(())
    }

    fn geistern(&mut self, bild: &Bild, von: Rechteck, nach: Rechteck, dauer: f64, zurueck: bool, skala: f64, b: &mut Bericht) -> Result<()> {
        let (t0, s0) = (jetzt(), self.statistik());
        let mut t = t0;
        loop {
            let l = ((t - t0) / dauer).min(1.0);
            let f = if zurueck { 1.0 - l } else { l };
            netz::geist(&mut self.ecken, von, nach, f, bild.b as f64, bild.h as f64, netz::RAND * skala);
            self.malen(Some(bild), geist::deckkraft(f), 1.0, skala)?;
            b.aufwand.push((jetzt() - t) * 1000.0);
            self.takt();
            let n = jetzt();
            b.bilder.push((n - t) * 1000.0);
            t = n;
            if l >= 1.0 {
                break;
            }
        }
        let s1 = self.statistik();
        b.gezeigt = s1.0.wrapping_sub(s0.0);
        b.takte = s1.1.wrapping_sub(s0.1);
        Ok(())
    }

    /// In die Taskleiste fliessen und dann wirklich minimieren
    pub fn verkleinern(&mut self, h: HWND, nach: Rechteck, dauer: f64) -> Result<Bericht> {
        let mut b = Bericht { start: jetzt(), ..Default::default() };
        if std::env::var_os("LAUT").is_some() { println!("   Beginn {:.3}", b.start % 100.0); }
        let skala = unsafe { GetDpiForWindow(h) } as f64 / 96.0;
        let _ruhig = OhneUebergang::neu(h)?;
        let _vorhang = Vorhang([self.hwnd, self.fang]);
        let (bild, von, tarnung) = self.uebernehmen(h, skala, &mut b)?;
        let e = self.geistern(&bild, von, nach, dauer, false, skala, &mut b);
        unsafe {
            // Minimieren, solange es getarnt ist: keine zweite Animation von Windows
            let _ = ShowWindow(h, SW_MINIMIZE);
            let _ = DwmFlush();
        }
        drop(tarnung);
        b.enttarnt = jetzt();
        self.flasche = Some((bild, nach, dauer));
        b.fertig = jetzt();
        e.map(|_| b)
    }

    /// Aus der Taskleiste herausfliessen. `aktivieren`: Fenster bekommt danach den Fokus.
    pub fn wiederherstellen(&mut self, h: HWND, aktivieren: bool) -> Result<Bericht> {
        let mut b = Bericht { start: jetzt(), ..Default::default() };
        if std::env::var_os("LAUT").is_some() { println!("   Beginn {:.3}", b.start % 100.0); }
        let skala = unsafe { GetDpiForWindow(h) } as f64 / 96.0;
        let _ruhig = OhneUebergang::neu(h)?;
        let _vorhang = Vorhang([self.hwnd, self.fang]);
        let tarnung = Tarnung::neu(h, [self.hwnd, self.fang], &self.puls)?;
        b.getarnt = jetzt();
        unsafe {
            let _ = ShowWindow(h, if aktivieren { SW_RESTORE } else { SW_SHOWNOACTIVATE });
        }
        let Some((bild, nach, dauer)) = self.flasche.take() else { return Ok(b) };
        self.bereitmachen()?;
        let von = eck(rahmen(h)?);
        self.malen(None, 0.0, 0.0, skala)?;
        self.zeigen();
        self.takt();
        b.sichtbar = jetzt();
        self.geistern(&bild, von, nach, dauer * 0.9, true, skala, &mut b)?;
        self.uebergeben(tarnung, &bild, skala, &mut b)?;
        Ok(b)
    }

    pub fn fenster(&self) -> (HWND, HWND) {
        (self.hwnd, self.fang)
    }
}

impl Drop for Ebene {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.fang);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Fehlerwege mit einem kleinen Fenster ausserhalb des Bildschirms (nimmt nie den Fokus)
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard, atomic::{AtomicBool, Ordering::SeqCst}};

    /// Links ausserhalb aller Bildschirme, damit die Tests niemanden stoeren
    const X: i32 = -6000;
    static NACHEINANDER: Mutex<()> = Mutex::new(());
    fn allein() -> MutexGuard<'static, ()> {
        NACHEINANDER.lock().unwrap_or_else(|e| e.into_inner())
    }

    static MINDEST: AtomicBool = AtomicBool::new(false);
    unsafe extern "system" fn fproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            match m {
                WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
                // haengende Oberflaeche nachstellen
                WM_APP => { std::thread::sleep(Duration::from_millis(wp.0 as u64)); LRESULT(0) }
                WM_APP2 => { let _ = DestroyWindow(h); LRESULT(0) }
                WM_GETMINMAXINFO if MINDEST.load(SeqCst) => {
                    (*(lp.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 400, y: 300 };
                    LRESULT(0)
                }
                _ => DefWindowProcW(h, m, wp, lp),
            }
        }
    }
    const WM_APP2: u32 = WM_APP + 1;

    fn fenster() -> HWND {
        let (s, e) = mpsc::channel();
        std::thread::spawn(move || unsafe {
            let hi = GetModuleHandleW(None).unwrap();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(fproc), hInstance: hi.into(), lpszClassName: w!("VeloEffektTest"), hbrBackground: HBRUSH(6 as _), ..Default::default() });
            let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("VeloEffektTest"), w!(""), WS_POPUP | WS_THICKFRAME, X + 60, 60, 320, 200, None, None, Some(hi.into()), None).unwrap();
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            s.send(h.0 as isize).unwrap();
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() { DispatchMessageW(&m); }
        });
        let h = HWND(e.recv().unwrap() as _);
        std::thread::sleep(Duration::from_millis(60));
        h
    }
    fn getarnt(h: HWND) -> bool {
        let mut c = 0u32;
        unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as *mut c_void, 4).unwrap() };
        c != 0
    }
    fn weg(h: HWND) { unsafe { let _ = PostMessageW(Some(h), WM_APP2, WPARAM(0), LPARAM(0)); } }
    fn sichtbar(h: HWND) -> bool { unsafe { IsWindowVisible(h).as_bool() && !getarnt(h) } }
    fn ebene() -> Ebene {
        unsafe { let _ = windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
        Ebene::neu(POINT { x: 60, y: 60 }).unwrap()
    }
    /// Zeiger, der `dauer` Sekunden nach rechts zieht
    fn zug(dauer: f64) -> impl FnMut() -> Zeiger {
        let los = jetzt();
        move || { let t = jetzt() - los; Zeiger { ort: v(X as f64 + 100.0 + 300.0 * t.min(dauer), 70.0), gedrueckt: t < dauer } }
    }

    #[test]
    fn absturz_beim_ziehen_laesst_kein_unsichtbares_fenster_zurueck() {
        let _a = allein();
        let (h, mut e) = (fenster(), ebene());
        let mut n = 0;
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            e.ziehen(h, &mut || { n += 1; if n > 5 { panic!("Absicht") } Zeiger { ort: v(X as f64 + 100.0, 70.0), gedrueckt: true } }, &|_, _| Ende::Hier).map(|_| ())
        }));
        assert!(r.is_err());
        let (t, s) = (getarnt(h), sichtbar(e.hwnd));
        weg(h);
        assert!(!t, "Fenster bleibt unsichtbar");
        assert!(!s, "Ebene bleibt stehen");
    }

    #[test]
    fn haengende_oberflaeche_macht_das_fenster_nicht_dauerhaft_unsichtbar() {
        let _a = allein();
        let (h, mut e) = (fenster(), ebene());
        let roh = h.0 as isize;
        let spaeter = std::thread::spawn(move || {
            let h = HWND(roh as _);
            std::thread::sleep(Duration::from_millis(200));
            unsafe { let _ = PostMessageW(Some(h), WM_APP, WPARAM(4500), LPARAM(0)); }
            std::thread::sleep(Duration::from_millis(2800));
            getarnt(h)
        });
        let r = e.ziehen(h, &mut zug(0.4), &|_, _| Ende::Hier);
        let noch = spaeter.join().unwrap();
        let (t, s) = (getarnt(h), sichtbar(e.hwnd));
        weg(h);
        assert!(!noch, "nach 3 s Haengen noch unsichtbar");
        assert!(r.is_ok() && !t && !s);
    }

    #[test]
    fn geschlossenes_fenster_beim_ziehen_raeumt_die_ebene_weg() {
        let _a = allein();
        let (h, mut e) = (fenster(), ebene());
        let mut n = 0;
        let r = e.ziehen(h, &mut || { n += 1; if n == 20 { weg(h) } Zeiger { ort: v(X as f64 + 100.0 + n as f64, 70.0), gedrueckt: n < 90 } }, &|_, _| Ende::Hier);
        assert!(r.is_err());
        assert!(!sichtbar(e.hwnd) && !sichtbar(e.fang));
    }

    /// Schneller Wurf oder haengendes Bild: Zwischen letzter Abfrage und Loslassen liegt ein Sprung
    #[test]
    fn beim_loslassen_zaehlt_die_letzte_stelle_des_zeigers() {
        let _a = allein();
        let (h, mut e) = (fenster(), ebene());
        let vorher = rahmen(h).unwrap();
        let mut n = 0;
        let r = e.ziehen(h, &mut || { n += 1; if n < 10 { Zeiger { ort: v(X as f64 + 100.0, 70.0), gedrueckt: true } } else { Zeiger { ort: v(X as f64 + 140.0, 95.0), gedrueckt: false } } }, &|_, _| Ende::Hier);
        let nachher = rahmen(h).unwrap();
        weg(h);
        r.unwrap();
        assert_eq!((nachher.left - vorher.left, nachher.top - vorher.top), (40, 25));
    }

    #[test]
    fn nimmt_das_fenster_eine_andere_groesse_an_endet_das_gelee_genau_dort() {
        let _a = allein();
        let (h, mut e) = (fenster(), ebene());
        MINDEST.store(true, SeqCst);
        let r = e.ziehen(h, &mut zug(0.1), &|_, _| Ende::Platz(Rechteck { x: X as f64 + 80.0, y: 80.0, b: 200.0, h: 150.0 }));
        MINDEST.store(false, SeqCst);
        let echt = eck(rahmen(h).unwrap());
        // die zuletzt gemalten Eckpunkte ohne Schattenrand
        let (a, z) = (e.ecken[netz::SPALTEN + 2], e.ecken[netz::PUNKTE - netz::SPALTEN - 3]);
        weg(h);
        r.unwrap();
        assert!(echt.b > 300.0, "{echt:?}");
        for (ist, soll) in [(a.ort[0], echt.x), (a.ort[1], echt.y), (z.ort[0], echt.x + echt.b), (z.ort[1], echt.y + echt.h)] {
            assert!((ist as f64 - soll).abs() < 0.6, "Ebene {ist}, Fenster {soll}");
        }
    }

    #[test]
    fn neue_bildschirmgroesse_wird_vor_dem_naechsten_zug_uebernommen() {
        let _a = allein();
        let mut e = ebene();
        let soll = e.gr;
        e.gr = (800, 600);
        e.bereitmachen().unwrap();
        e.gr = (800, 600);
        e.bereitmachen().unwrap();
        let d = unsafe { e.kette.as_ref().unwrap().sc.GetDesc1().unwrap() };
        assert_eq!((e.gr, (d.Width, d.Height)), (soll, soll));
    }

    #[test]
    fn viele_zuege_sammeln_nichts_an() {
        let _a = allein();
        let (h, mut e) = (fenster(), ebene());
        let zahl = || unsafe {
            let mut n = 0;
            GetProcessHandleCount(GetCurrentProcess(), &mut n).unwrap();
            (n, GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS), GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS))
        };
        let speicher = |e: &Ebene| unsafe {
            let mut i = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            e.z.adapter.cast::<IDXGIAdapter3>().unwrap().QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut i).unwrap();
            i.CurrentUsage as f64 / 1048576.0
        };
        let runde = |e: &mut Ebene| {
            // kleiner Klick ohne Bewegung: schnell in Ruhe
            let los = jetzt();
            e.ziehen(h, &mut || Zeiger { ort: v(X as f64 + 100.0, 70.0), gedrueckt: jetzt() - los < 0.05 }, &|_, _| Ende::Hier).unwrap();
            e.freigeben().unwrap();
        };
        for _ in 0..4 { runde(&mut e) }
        std::thread::sleep(Duration::from_millis(1000));
        let (a, ga) = (zahl(), speicher(&e));
        for _ in 0..12 { runde(&mut e) }
        std::thread::sleep(Duration::from_millis(1000));
        let (b, gb) = (zahl(), speicher(&e));
        weg(h);
        println!("Handles/GDI/USER {a:?} -> {b:?}, Grafik {ga:.1} -> {gb:.1} MB");
        assert!(b.0 <= a.0 + 6 && b.1 <= a.1 + 1 && b.2 <= a.2 + 1, "{a:?} -> {b:?}");
        assert!(gb < ga + 8.0, "Grafikspeicher {ga:.1} -> {gb:.1} MB");
    }
}
