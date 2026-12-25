//! Der Effekt-Thread. Aufträge kommen über einen Kanal, kein Aufruf wartet auf ihn.
use crate::{
    geometry::*, hand::{Hand, Mouse, Report}, layer::{self, Layer}, load::{Load, Rest},
    play::{Bottle, Docked, End, Play, bring_back}, system::{self, Reason, now}, taskbar::Button,
};
use std::{sync::{Arc, Mutex, atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst}, mpsc}, time::{Duration, Instant}};
use windows::Win32::{Foundation::*, System::Threading::*, UI::{HiDpi::*, WindowsAndMessaging::*}};

/// Bildpuffer frei nach so viel Ruhe, Bild für den Rückweg aus der Taskleiste weg nach dieser Zeit
const BUFFERS: Duration = Duration::from_secs(4);
const BOTTLE: Duration = Duration::from_secs(5 * 60);
/// So viele Fehler der Ebene hintereinander, dann ist Schluss
const FAULTS: u32 = 3;

/// Welche Effekte an sind und wie das echte Fenster aussieht
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub wobble: bool,
    pub genie: bool,
    pub burn: bool,
    /// Eckenradius des echten Fensters in CSS-Pixeln
    pub radius: f64,
    /// Hat das echte Fenster selbst einen Schatten?
    pub shadow: bool,
}
impl Default for Options {
    fn default() -> Self {
        Options { wobble: false, genie: false, burn: false, radius: 8.0, shadow: true }
    }
}
impl Options {
    fn any(&self) -> bool {
        self.wobble || self.genie || self.burn
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Status {
    pub available: bool,
    /// Warum nicht. `to_string()` ist ein Satz für die Oberfläche.
    pub reason: Option<Reason>,
}
impl From<Option<Reason>> for Status {
    fn from(reason: Option<Reason>) -> Self {
        Status { available: reason.is_none(), reason }
    }
}

type Done = Box<dyn FnOnce() + Send>;

enum Order {
    Set(Options),
    Drag,
    Minimize(Option<Rect>),
    Restore(Option<Rect>, Done),
    Close(Done),
    Quit,
}

/// Was der Thread nach außen meldet
#[derive(Default)]
struct Shared {
    rest: Mutex<(Option<Rest>, bool)>,
    waiting: AtomicUsize,
    /// Alles aus: Auch ein laufender Effekt springt ans Ende.
    quit: AtomicBool,
}

/// Weckt den Thread, der zugleich auf Fensternachrichten wartet
struct Bell(isize);
impl Bell {
    fn handle(&self) -> HANDLE {
        HANDLE(self.0 as _)
    }
}
impl Drop for Bell {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle());
        }
    }
}

/// Fenster-Effekte für ein Fenster. Geht einer nicht, passiert dasselbe ganz normal ohne ihn.
/// Beim Fallenlassen endet der Thread, das Fenster ist danach wieder echt.
pub struct Effects {
    orders: mpsc::Sender<Order>,
    bell: Arc<Bell>,
    shared: Arc<Shared>,
}

impl Effects {
    /// `native_drag` soll Windows das Fenster ziehen lassen (in Tauri `start_dragging`). Es läuft im Effekt-Thread.
    pub fn start(window: HWND, native_drag: impl Fn() + Send + 'static) -> std::io::Result<Effects> {
        Self::with_hand(window, Box::new(Mouse(native_drag)))
    }

    /// Mit eigenem Zeiger, für Tests und Demo
    pub fn with_hand(window: HWND, hand: Box<dyn Hand>) -> std::io::Result<Effects> {
        let bell = unsafe { CreateEventW(None, false, false, None) }.map_err(|e| std::io::Error::from_raw_os_error(e.code().0))?;
        let bell = Arc::new(Bell(bell.0 as isize));
        let shared = Arc::<Shared>::default();
        let (orders, rx) = mpsc::channel();
        let (raw, b, s) = (window.0 as isize, bell.clone(), shared.clone());
        std::thread::Builder::new().name("effekt".into()).spawn(move || {
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
            Worker::new(HWND(raw as _), hand, s).serve(&rx, &b);
        })?;
        Ok(Effects { orders, bell, shared })
    }

    fn send(&self, o: Order) {
        self.shared.waiting.fetch_add(1, SeqCst);
        // Ohne Thread wenigstens Bescheid geben, sonst wartet jemand ewig
        if let Err(mpsc::SendError(Order::Restore(_, done) | Order::Close(done))) = self.orders.send(o) {
            done();
        }
        unsafe {
            let _ = SetEvent(self.bell.handle());
        }
    }

    /// Einstellungen übernehmen. Ab Werk ist alles aus.
    pub fn set(&self, options: Options) {
        self.send(Order::Set(options));
    }
    /// Beim Drücken der linken Maustaste in der Titelleiste rufen. Ein bloßer Klick bleibt ohne Folgen.
    pub fn drag(&self) {
        self.send(Order::Drag);
    }
    /// Minimieren. `target`: Knopf in der Taskleiste, sonst sucht ihn das Crate selbst.
    pub fn minimize(&self, target: Option<Rect>) {
        self.send(Order::Minimize(target));
    }
    /// Minimiertes oder verstecktes Fenster zeigen und aktivieren. `done` läuft danach im Effekt-Thread.
    pub fn restore(&self, target: Option<Rect>, done: impl FnOnce() + Send + 'static) {
        self.send(Order::Restore(target, Box::new(done)));
    }
    /// Fenster verstecken. `done` läuft danach im Effekt-Thread, auch wenn der Effekt scheitert.
    pub fn close(&self, done: impl FnOnce() + Send + 'static) {
        self.send(Order::Close(Box::new(done)));
    }

    /// Gehen Effekte gerade?
    pub fn status(&self) -> Status {
        let (rest, broken) = *self.shared.rest.lock().unwrap_or_else(|e| e.into_inner());
        reason(rest, broken).or_else(system::obstacle).into()
    }
}
impl Drop for Effects {
    fn drop(&mut self) {
        self.shared.quit.store(true, SeqCst);
        self.send(Order::Quit);
    }
}

/// Ob Effekte auf diesem PC gehen, auch ohne laufenden Thread
pub fn status() -> Status {
    system::obstacle().into()
}

fn reason(rest: Option<Rest>, broken: bool) -> Option<Reason> {
    match rest {
        _ if broken => Some(Reason::Graphics),
        Some(Rest::Session) => Some(Reason::Overloaded),
        Some(Rest::Until(t)) if t > Instant::now() => Some(Reason::Busy),
        _ => None,
    }
}

struct Worker {
    h: HWND,
    hand: Box<dyn Hand>,
    shared: Arc<Shared>,
    options: Options,
    layer: Option<Layer>,
    load: Load,
    hdr: bool,
    faults: u32,
    docked: Option<Docked>,
    bottle: Option<Bottle>,
    button: Button,
    used: Instant,
    buffers: Duration,
    keep: Duration,
}

impl Worker {
    fn new(h: HWND, hand: Box<dyn Hand>, shared: Arc<Shared>) -> Self {
        Worker { h, hand, shared, options: Options::default(), layer: None, load: Load::default(), hdr: false, faults: 0, docked: None, bottle: None, button: Button::default(), used: Instant::now(), buffers: BUFFERS, keep: BOTTLE }
    }

    fn serve(&mut self, orders: &mpsc::Receiver<Order>, bell: &Bell) {
        loop {
            while let Ok(o) = orders.try_recv() {
                self.shared.waiting.fetch_sub(1, SeqCst);
                if !self.handle(o) {
                    return;
                }
            }
            let wait = self.tidy(Instant::now()).map_or(INFINITE, |d| d.as_millis().min(u32::MAX as u128 - 1) as u32 + 1);
            unsafe { MsgWaitForMultipleObjectsEx(Some(&[bell.handle()]), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
            layer::pump();
        }
    }

    fn handle(&mut self, o: Order) -> bool {
        match o {
            Order::Quit => return false,
            Order::Set(o) => {
                self.options = o;
                if o.genie {
                    self.button.look(self.h);
                }
            }
            Order::Drag => self.drag(),
            Order::Minimize(to) => self.minimize(to),
            Order::Restore(to, done) => {
                self.restore(to);
                done();
            }
            Order::Close(done) => {
                self.close();
                done();
            }
        }
        self.warm();
        self.publish();
        true
    }

    fn publish(&self) {
        let new = (self.load.rest(Instant::now()), self.faults >= FAULTS);
        *self.shared.rest.lock().unwrap_or_else(|e| e.into_inner()) = new;
    }

    fn blocked(&self) -> bool {
        reason(self.load.rest(Instant::now()), self.faults >= FAULTS).or_else(system::quick).is_some() || self.hdr
    }

    /// Ebene vorab anlegen, das dauert rund 0,1 s. Ohne eingeschaltete Effekte verschwindet sie samt ihrem Speicher.
    fn warm(&mut self) {
        if self.layer.as_ref().is_some_and(|l| !self.options.any() || l.stale()) {
            self.drop_layer();
        }
        if self.layer.is_some() || !self.options.any() {
            return;
        }
        self.hdr = system::hdr();
        if self.blocked() {
            return;
        }
        let at = system::frame(self.h).unwrap_or_default().at(0.5, 0.5);
        match Layer::new(at) {
            Ok(l) => self.layer = Some(l),
            Err(_) => self.faults += 1,
        }
    }
    fn drop_layer(&mut self) {
        // Das Bild gehört zur selben Grafikkarte
        self.bottle = None;
        self.layer = None;
    }

    /// Führt einen Ablauf aus. `None`: Der Effekt ist aus, geht gerade nicht oder ist gescheitert.
    fn play<T>(&mut self, on: bool, kind: &'static str, f: impl FnOnce(&mut Play, &mut Option<Docked>) -> windows::core::Result<T>) -> Option<T> {
        if !on || self.blocked() {
            return None;
        }
        let layer = self.layer.as_mut()?;
        self.load.period = system::period(self.h);
        self.load.begin();
        let mut p = Play { h: self.h, layer, hand: self.hand.as_mut(), load: &mut self.load, options: self.options, waiting: &self.shared.waiting, quit: &self.shared.quit, report: Report { kind, start: now(), ..Default::default() } };
        let r = f(&mut p, &mut self.docked);
        let report = std::mem::take(&mut p.report);
        self.hand.report(&report);
        self.used = Instant::now();
        match r {
            Ok(r) => {
                self.faults = 0;
                Some(r)
            }
            Err(e) => {
                // Ein geschlossenes Fenster ist kein Fehler der Grafikkarte
                if e.code() != ERROR_INVALID_WINDOW_HANDLE.to_hresult() {
                    self.faults += 1;
                    self.drop_layer();
                }
                None
            }
        }
    }

    fn drag(&mut self) {
        if self.options.genie {
            self.button.look(self.h);
        }
        let end = self.play(self.options.wobble, "drag", |p, docked| p.drag(docked));
        if !matches!(end, Some(End::Click | End::Done)) && self.hand.pointer().down {
            self.hand.native_drag();
        }
    }

    fn minimize(&mut self, to: Option<Rect>) {
        let target = to.or_else(|| self.options.genie.then(|| self.button.get().button).flatten()).unwrap_or_else(|| system::taskbar(self.h));
        self.bottle = self.play(self.options.genie, "minimize", |p, _| p.minimize(target)).flatten();
        unsafe {
            if !IsIconic(self.h).as_bool() {
                let _ = ShowWindowAsync(self.h, SW_MINIMIZE);
            }
        }
    }

    fn close(&mut self) {
        // Zurück kommt es über das Symbol im Infobereich
        let genie = self.options.genie;
        let target = genie.then(|| self.button.get().tray).flatten().unwrap_or_else(|| system::tray(self.h));
        let on = self.options.burn || genie;
        self.bottle = self.play(on, "close", |p, _| p.close(target)).flatten().filter(|_| genie);
        unsafe {
            if IsWindowVisible(self.h).as_bool() {
                let _ = ShowWindow(self.h, SW_HIDE);
            }
        }
    }

    fn restore(&mut self, to: Option<Rect>) {
        let gone = unsafe { IsIconic(self.h).as_bool() || !IsWindowVisible(self.h).as_bool() };
        if let Some(b) = self.bottle.take().filter(|_| gone) {
            let target = to.unwrap_or(b.target);
            if self.play(self.options.genie, "restore", |p, _| p.restore(&b, target)).is_some() {
                self.button.look(self.h);
                return;
            }
        }
        bring_back(self.h, self.hand.activate());
    }

    /// Speicher freigeben, der lange genug ungenutzt ist. Gibt zurück, wann wieder nachzusehen ist.
    fn tidy(&mut self, now: Instant) -> Option<Duration> {
        let left = |since: Instant, limit: Duration| limit.checked_sub(now.saturating_duration_since(since)).filter(|d| !d.is_zero());
        if self.layer.as_ref().is_some_and(|l| l.stale()) {
            // Bildschirme oder HDR geändert. Das Bild in der Taskleiste ginge verloren, sein Rückweg läuft dann ohne Effekt.
            self.warm();
            self.publish();
        }
        let bottle = self.bottle.as_ref().and_then(|b| left(b.since, self.keep));
        if bottle.is_none() {
            self.bottle = None;
        }
        let buffers = self.layer.as_mut().filter(|l| l.has_buffers()).and_then(|l| {
            let d = left(self.used, self.buffers);
            if d.is_none() {
                let _ = l.free();
            }
            d
        });
        [bottle, buffers].into_iter().flatten().min()
    }
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
