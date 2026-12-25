//! Durchklickbare Ebene über allen Fenstern: Fenster, Bildpuffer, Bildtakt, Tarnen und Aufdecken. Was sie zeigt, bestimmen
//! die Effekte.
use crate::{effect::{Effect, Look, SHADERS}, geometry::*, mesh, photo::Photo, renderer::*, snap::{self, Preview}, system::{self, attr, now, some}};
use std::{ffi::c_void, sync::{Arc, atomic::{AtomicU64, Ordering::Relaxed}, mpsc}, time::{Duration, Instant}};
use windows::Win32::{
    Foundation::*,
    Graphics::{Direct3D11::*, DirectComposition::*, Dwm::*, Dxgi::Common::*, Dxgi::*, Gdi::*},
    System::{LibraryLoader::GetModuleHandleW, Threading::*},
    UI::WindowsAndMessaging::*,
};
use windows::core::{Interface, Result, w};

const SHADOW: f64 = 0.42;
/// So lange blendet die Ebene am Ende aus, weil Acrylic am neuen Ort anders aussieht
const FADE: f64 = 0.16;

/// Klick auf das noch schwingende Fenster
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    pub at: V,
    pub right: bool,
}

struct Chain {
    swap: IDXGISwapChain2,
    ready: HANDLE,
    view: ID3D11RenderTargetView,
}
impl Drop for Chain {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.ready);
        }
    }
}

/// Eckenradius (bei 100 %) und Schatten. Beides wechselt weich.
#[derive(Clone, Copy, Default)]
struct Form {
    from: (f64, f64),
    to: (f64, f64),
    since: f64,
}
impl Form {
    fn get(&self) -> (f64, f64) {
        let t = smooth((now() - self.since) / 0.12);
        (mix(self.from.0, self.to.0, t), mix(self.from.1, self.to.1, t))
    }
}

pub(crate) struct Layer {
    hwnd: HWND,
    /// Unsichtbares Fenster, das Klicks auf das noch schwingende Fenster auffängt. Sonst gingen sie an das dahinter.
    catch: HWND,
    renderer: Renderer,
    factory: IDXGIFactory2,
    dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual,
    chain: Option<Chain>,
    origin: (i32, i32),
    size: (u32, u32),
    mesh: Vec<mesh::Vertex>,
    form: Form,
    scale: f64,
    /// Zeitpunkt des letzten gezeigten Bilds
    shown: f64,
    /// Lebenszeichen für den Wächter, zählt je Bild
    pulse: Arc<AtomicU64>,
    /// Test: Nach so vielen Bildern ist das Grafikgerät weg.
    #[cfg(test)]
    pub break_after: Option<u32>,
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                // Stelle, Taste und ein gesetztes Bit in eine Zahl
                SetWindowLongPtrW(h, GWLP_USERDATA, (lp.0 & 0xffff_ffff) << 2 | ((m == WM_RBUTTONDOWN) as isize) << 1 | 1);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

pub(crate) fn cloak(h: HWND, on: bool) -> Result<()> {
    attr(h, DWMWA_CLOAK, on as i32)
}

/// Solange es diesen Wert gibt, ist das echte Fenster unsichtbar. Wer ihn verliert (Fehler), deckt es wieder auf.
/// Hängt der Effekt-Thread (Oberfläche antwortet nicht, Grafiktreiber steht), tut das ein Wächter nach 1,5 s.
pub(crate) struct Cloak {
    h: HWND,
    _end: mpsc::Sender<()>,
}
impl Cloak {
    fn new(h: HWND, layer: [HWND; 2], pulse: &Arc<AtomicU64>) -> Result<Self> {
        let (_end, rx) = mpsc::channel::<()>();
        let (raw, layer, pulse) = (h.0 as isize, layer.map(|h| h.0 as isize), pulse.clone());
        let watch = move || {
            let (mut old, mut since) = (pulse.load(Relaxed), Instant::now());
            while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(Duration::from_millis(250)) {
                let p = pulse.load(Relaxed);
                if p != old {
                    (old, since) = (p, Instant::now());
                } else if since.elapsed() > Duration::from_millis(1500) {
                    let _ = cloak(HWND(raw as _), false);
                    // ShowWindow würde auf den hängenden Thread warten, Tarnen nicht
                    for l in layer {
                        let _ = cloak(HWND(l as _), true);
                    }
                    break;
                }
            }
        };
        std::thread::Builder::new().name("effekt-waechter".into()).spawn(watch).map_err(|_| windows::core::Error::from(E_OUTOFMEMORY))?;
        // Erst der Wächter, dann tarnen
        let c = Cloak { h, _end };
        cloak(h, true)?;
        Ok(c)
    }
}
impl Drop for Cloak {
    fn drop(&mut self) {
        let _ = cloak(self.h, false);
    }
}

/// Blendet Ebene und Fangfenster aus, egal wie der Effekt endet
pub(crate) struct Curtain([HWND; 2]);
impl Drop for Curtain {
    fn drop(&mut self) {
        for h in self.0 {
            hide(h);
        }
    }
}
fn hide(h: HWND) {
    unsafe {
        let _ = ShowWindow(h, SW_HIDE);
    }
}

/// Keine eigene Animation von Windows beim Minimieren, Maximieren und Wiederherstellen
pub(crate) struct Still(HWND);
impl Still {
    pub fn new(h: HWND) -> Self {
        let _ = attr(h, DWMWA_TRANSITIONS_FORCEDISABLED, 1i32);
        Still(h)
    }
}
impl Drop for Still {
    fn drop(&mut self) {
        let _ = attr(self.0, DWMWA_TRANSITIONS_FORCEDISABLED, 0i32);
    }
}

impl Layer {
    /// Muss in dem Thread laufen, der danach auch abspielt.
    pub fn new(at: V) -> Result<Self> {
        unsafe {
            let module = GetModuleHandleW(None)?;
            let class = w!("VeloEffects");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
            let factory: IDXGIFactory2 = CreateDXGIFactory1()?;
            let mut renderer = Renderer::new(&adapter_at(&factory, POINT { x: at.x as i32, y: at.y as i32 })?)?;
            for s in SHADERS {
                renderer.prepare(s)?;
            }
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&renderer.device.cast::<IDXGIDevice>()?)?;
            let (origin, size) = system::desktop();
            let style = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let window = |style, r: (i32, i32, i32, i32)| CreateWindowExW(style, class, w!(""), WS_POPUP, r.0, r.1, r.2, r.3, None, None, Some(module.into()), None);
            let hwnd = Owned(window(style | WS_EX_LAYERED | WS_EX_TRANSPARENT, (origin.0, origin.1, size.0 as i32, size.1 as i32))?);
            SetLayeredWindowAttributes(hwnd.0, COLORREF(0), 255, LWA_ALPHA)?;
            let catch = Owned(window(style, (0, 0, 10, 10))?);
            for h in [hwnd.0, catch.0] {
                // ohne das blendet Windows die Ebene weich ein
                attr(h, DWMWA_TRANSITIONS_FORCEDISABLED, 1i32)?;
                attr(h, DWMWA_EXCLUDED_FROM_PEEK, 1i32)?;
            }
            let _target = dcomp.CreateTargetForHwnd(hwnd.0, true)?;
            let visual = dcomp.CreateVisual()?;
            _target.SetRoot(&visual)?;
            dcomp.Commit()?;
            let layer = Layer {
                hwnd: hwnd.0,
                catch: catch.0,
                renderer,
                factory,
                dcomp,
                _target,
                visual,
                chain: None,
                origin,
                size,
                mesh: Vec::new(),
                form: Form::default(),
                scale: 1.0,
                shown: 0.0,
                pulse: Arc::default(),
                #[cfg(test)]
                break_after: None,
            };
            // Ab hier räumt `Layer` selbst auf
            std::mem::forget((hwnd, catch));
            Ok(layer)
        }
    }

    /// Bildschirme oder Grafikkarten haben sich geändert (auch HDR an oder aus)
    pub fn stale(&self) -> bool {
        unsafe { !self.factory.IsCurrent().as_bool() }
    }

    /// Bildpuffer anlegen. Kostet Grafikspeicher, deshalb erst beim Drücken der Maustaste.
    fn prepare(&mut self) -> Result<()> {
        let new = system::desktop();
        if new != (self.origin, self.size) {
            // Bildschirm dazu, weg oder andere Auflösung
            self.free()?;
            (self.origin, self.size) = new;
            unsafe { SetWindowPos(self.hwnd, None, self.origin.0, self.origin.1, self.size.0 as i32, self.size.1 as i32, SWP_NOZORDER | SWP_NOACTIVATE)? };
        }
        if self.chain.is_some() {
            return Ok(());
        }
        unsafe {
            let d = DXGI_SWAP_CHAIN_DESC1 {
                Width: self.size.0,
                Height: self.size.1,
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
            let swap: IDXGISwapChain2 = self.factory.CreateSwapChainForComposition(&self.renderer.device, &d, None)?.cast()?;
            swap.SetMaximumFrameLatency(1)?;
            let back: ID3D11Texture2D = swap.GetBuffer(0)?;
            let mut view = None;
            self.renderer.device.CreateRenderTargetView(&back, None, Some(&mut view))?;
            let view = some(view)?;
            self.visual.SetContent(&swap)?;
            self.dcomp.Commit()?;
            self.chain = Some(Chain { ready: swap.GetFrameLatencyWaitableObject(), swap, view });
        }
        Ok(())
    }

    /// Bildpuffer wieder freigeben, nach ein paar Sekunden Ruhe
    pub fn free(&mut self) -> Result<()> {
        if self.chain.is_none() {
            return Ok(());
        }
        unsafe {
            self.visual.SetContent(None)?;
            self.dcomp.Commit()?;
            self.dcomp.WaitForCommitCompletion()?;
            self.renderer.context.ClearState();
        }
        self.chain = None;
        self.renderer.trim()
    }
    pub fn has_buffers(&self) -> bool {
        self.chain.is_some()
    }

    /// Fenster fotografieren und alles bereitlegen. Zu sehen ist davon nichts.
    pub fn photograph(&mut self, h: HWND) -> Result<(Image, Rect)> {
        system::check(h)?;
        if now() - self.shown < 0.05 {
            // Die Ebene verschwindet gerade erst, sie darf nicht mit aufs Bild
            hide(self.hwnd);
            unsafe {
                let _ = DwmFlush();
            }
        }
        let r = system::frame(h)?;
        let p = Photo::take(h, r)?;
        let image = self.renderer.image(p.pixels, p.w, p.h)?;
        // Hochladen jetzt anstoßen, nicht erst beim ersten Bild
        unsafe { self.renderer.context.Flush() };
        self.scale = system::scale(h);
        self.prepare()?;
        Ok((image, r))
    }

    /// Ecken und Schatten sofort so
    pub fn shape(&mut self, radius: f64, shadow: bool) {
        self.form = Form { from: (radius, shadow as i32 as f64), to: (radius, shadow as i32 as f64), since: 0.0 };
    }
    /// Ecken und Schatten weich dorthin
    pub fn reshape(&mut self, radius: f64, shadow: bool) {
        self.form = Form { from: self.form.get(), to: (radius, shadow as i32 as f64), since: now() };
    }

    pub fn curtain(&self) -> Curtain {
        Curtain([self.hwnd, self.catch])
    }

    pub fn draw(&mut self, e: &dyn Effect, image: &Image, fade: f64, preview: Option<&Preview>) -> Result<()> {
        #[cfg(test)]
        if let Some(n) = &mut self.break_after {
            if *n == 0 {
                return Err(DXGI_ERROR_DEVICE_REMOVED.into());
            }
            *n -= 1;
        }
        let Some(chain) = &self.chain else { return Err(E_POINTER.into()) };
        let to = Target { view: &chain.view, origin: self.origin, size: self.size };
        self.renderer.clear(&to);
        let time = now() % 1000.0;
        if let Some(p) = preview.filter(|p| p.opacity > 0.0) {
            let size = (p.rect.w, p.rect.h);
            mesh::build(&mut self.mesh, size, 1.0, |at| (v(p.rect.x + at.x, p.rect.y + at.y), 0.0));
            self.renderer.draw(&to, None, &Layout { shader: snap::SHADER, mesh: &self.mesh, size, look: Look { opacity: p.opacity, shadow: 0.0, progress: 0.0 }, radius: 0.0, scale: self.scale, time })?;
        }
        mesh::of(&mut self.mesh, image.size(), mesh::MARGIN * self.scale, e);
        let (radius, shadow) = self.form.get();
        let look = e.look();
        let look = Look { opacity: look.opacity * fade, shadow: look.shadow * shadow * SHADOW, ..look };
        self.renderer.draw(&to, Some(image), &Layout { shader: e.shader(), mesh: &self.mesh, size: image.size(), look, radius: radius * self.scale, scale: self.scale, time })?;
        unsafe { chain.swap.Present(0, DXGI_PRESENT(0)).ok()? };
        self.shown = now();
        Ok(())
    }

    /// Auf den nächsten Bildtakt warten und nebenbei eigene Nachrichten abarbeiten
    pub fn tick(&mut self) {
        self.beat();
        if let Some(c) = &self.chain {
            // Nie Bilder anstauen: Unter Last liefe der Schirm sonst der Rechnung hinterher
            unsafe { WaitForSingleObject(c.ready, 100) };
        }
    }
    /// Nur der Bildtakt, ohne dass etwas gezeigt wurde
    pub fn beat(&mut self) {
        self.pulse.fetch_add(1, Relaxed);
        unsafe {
            if system::clock().is_none_or(|c| c(0, std::ptr::null(), 100) == WAIT_FAILED.0) {
                std::thread::sleep(Duration::from_millis(4));
            }
        }
        pump();
    }

    /// Warten, bis das zuletzt gezeigte Bild gerechnet UND auf dem Schirm ist. DwmFlush allein genügt nicht:
    /// Bei ausgelasteter Grafikkarte wären sonst Ebene und echtes Fenster gleichzeitig zu sehen.
    fn arrived(&self) -> Result<()> {
        unsafe {
            let mut q = None;
            self.renderer.device.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut q))?;
            let q = some(q)?;
            let c = &self.renderer.context;
            c.End(&q);
            c.Flush();
            let (t, mut done) = (now(), 0i32);
            while now() - t < 1.0 {
                c.GetData(&q, Some(&mut done as *mut _ as *mut c_void), 4, 0)?;
                if done != 0 {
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

    fn show(&self) -> Result<()> {
        // Der Wächter kann beide beim letzten Mal getarnt haben
        for h in [self.hwnd, self.catch] {
            let _ = cloak(h, false);
        }
        unsafe { SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW) }
    }

    /// Das Fenster deckungsgleich in der Ebene zeigen, dann das echte tarnen. `real`: Hat es selbst schon Ecken und Schatten?
    pub fn cover(&mut self, h: HWND, e: &dyn Effect, image: &Image) -> Result<Cloak> {
        self.draw(e, image, 1.0, None)?;
        self.show()?;
        self.tick();
        // Erst tarnen, wenn die Ebene sicher auf dem Schirm ist. Bis dahin ist beides gleich, also kein Flackern.
        self.arrived()?;
        self.hidden(h)
    }
    /// Das echte Fenster tarnen, ohne vorher etwas zu zeigen
    pub fn hidden(&self, h: HWND) -> Result<Cloak> {
        Cloak::new(h, [self.hwnd, self.catch], &self.pulse)
    }
    /// Ebene mit dem ersten Bild zeigen, etwa wenn das Fenster erst auftaucht
    pub fn appear(&mut self, e: &dyn Effect, image: &Image) -> Result<()> {
        self.prepare()?;
        self.draw(e, image, 1.0, None)?;
        self.show()?;
        self.tick();
        Ok(())
    }

    /// Echtes Fenster unter der deckungsgleichen Ebene aufdecken
    pub fn uncover(&mut self, c: Cloak, e: &dyn Effect, image: &Image) -> Result<()> {
        self.draw(e, image, 1.0, None)?;
        self.tick();
        self.arrived()?;
        drop(c);
        // Zeit, bis das Fenster samt Acrylic fertig zusammengesetzt ist
        for _ in 0..3 {
            self.draw(e, image, 1.0, None)?;
            self.tick();
            unsafe {
                let _ = DwmFlush();
            }
        }
        Ok(())
    }
    /// Ebene ausblenden, bis `cut` etwas Dringenderes meldet
    pub fn fade(&mut self, e: &dyn Effect, image: &Image, cut: impl Fn() -> bool) -> Result<()> {
        let start = now();
        loop {
            let t = (now() - start) / FADE;
            if t >= 1.0 || cut() {
                break;
            }
            self.draw(e, image, 1.0 - smooth(t), None)?;
            self.tick();
        }
        hide(self.hwnd);
        Ok(())
    }

    /// Klicks in diesem Rechteck auffangen
    pub fn catch(&self, r: Rect) {
        let r = system::raw(r);
        unsafe {
            SetWindowLongPtrW(self.catch, GWLP_USERDATA, 0);
            let _ = SetWindowPos(self.catch, Some(HWND_TOPMOST), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }
    /// Aufgefangener Klick, jeder nur einmal
    pub fn click(&self) -> Option<Click> {
        unsafe {
            let n = SetWindowLongPtrW(self.catch, GWLP_USERDATA, 0);
            if n & 1 == 0 {
                return None;
            }
            let mut p = POINT { x: (n >> 2) as i16 as i32, y: (n >> 18) as i16 as i32 };
            let _ = ClientToScreen(self.catch, &mut p);
            Some(Click { at: v(p.x as f64, p.y as f64), right: n & 2 != 0 })
        }
    }
    /// Ab hier nimmt das echte Fenster Klicks selbst an
    pub fn let_through(&self) {
        hide(self.catch);
    }

    #[cfg(test)]
    pub fn windows(&self) -> [HWND; 2] {
        [self.hwnd, self.catch]
    }
    #[cfg(test)]
    pub fn corners(&self) -> ([f32; 2], [f32; 2]) {
        (self.mesh[mesh::COLS + 2].pos, self.mesh[mesh::POINTS - mesh::COLS - 3].pos)
    }
    #[cfg(test)]
    pub fn fake_size(&mut self, size: (u32, u32)) {
        self.size = size;
    }
    #[cfg(test)]
    pub fn buffer_size(&mut self) -> (u32, u32) {
        self.prepare().unwrap();
        let d = unsafe { self.chain.as_ref().unwrap().swap.GetDesc1().unwrap() };
        (d.Width, d.Height)
    }
}

/// Fenster, das bei einem Fehler während des Anlegens wieder verschwindet
struct Owned(HWND);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        drop((Owned(self.hwnd), Owned(self.catch)));
    }
}

/// Eigene Nachrichten abarbeiten
pub(crate) fn pump() {
    unsafe {
        let mut m = MSG::default();
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&m);
        }
    }
}
