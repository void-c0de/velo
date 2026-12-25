//! Ganze Abläufe mit einem kleinen Fenster außerhalb des Bildschirms, das nie den Fokus nimmt
use super::*;
use crate::layer::Click;
use std::{ffi::c_void, sync::{MutexGuard, atomic::AtomicBool}};
use windows::Win32::{Graphics::{Dwm::*, Gdi::*}, System::LibraryLoader::GetModuleHandleW};
use windows::core::w;

/// Links außerhalb aller Bildschirme, damit die Tests niemanden stören
const X: i32 = -6000;
static ALONE: Mutex<()> = Mutex::new(());
static MINIMUM: AtomicBool = AtomicBool::new(false);

const GONE: u32 = WM_APP + 1;
unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            // hängende Oberfläche nachstellen
            WM_APP => {
                std::thread::sleep(Duration::from_millis(wp.0 as u64));
                LRESULT(0)
            }
            GONE => {
                let _ = DestroyWindow(h);
                LRESULT(0)
            }
            WM_GETMINMAXINFO if MINIMUM.load(SeqCst) => {
                (*(lp.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 400, y: 300 };
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

struct Window(HWND, #[allow(dead_code)] MutexGuard<'static, ()>);
impl Window {
    fn new() -> Self {
        let alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let module = GetModuleHandleW(None).unwrap();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: w!("VeloEffectsTest"), hbrBackground: HBRUSH(6 as _), ..Default::default() });
            let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("VeloEffectsTest"), w!(""), WS_POPUP | WS_THICKFRAME, X + 60, 60, 320, 200, None, None, Some(module.into()), None).unwrap();
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            tx.send(h.0 as isize).unwrap();
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                DispatchMessageW(&m);
            }
        });
        let h = HWND(rx.recv().unwrap() as _);
        std::thread::sleep(Duration::from_millis(60));
        Window(h, alone)
    }
    fn at(&self) -> Rect {
        system::frame(self.0).unwrap()
    }
    fn hang(&self, ms: usize) {
        unsafe { PostMessageW(Some(self.0), WM_APP, WPARAM(ms), LPARAM(0)).unwrap() };
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(Some(self.0), GONE, WPARAM(0), LPARAM(0));
        }
    }
}
fn cloaked(h: HWND) -> bool {
    let mut c = 0u32;
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as *mut c_void, 4).unwrap() };
    c != 0
}
fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() && !cloaked(h) }
}

/// Was die Hand erlebt hat
#[derive(Default)]
struct Seen {
    native: usize,
    clicks: Vec<Click>,
    reports: Vec<Report>,
}
/// Zeiger nach Drehbuch: Funktion der Sekunden seit der ersten Abfrage
struct Script<F> {
    path: F,
    start: Option<f64>,
    seen: Arc<Mutex<Seen>>,
}
impl<F: FnMut(f64) -> Pointer + Send> Hand for Script<F> {
    fn pointer(&mut self) -> Pointer {
        let t = now();
        (self.path)(t - *self.start.get_or_insert(t))
    }
    fn native_drag(&mut self) {
        self.seen.lock().unwrap().native += 1;
    }
    fn click(&mut self, _: HWND, c: Click) {
        self.seen.lock().unwrap().clicks.push(c);
    }
    fn activate(&self) -> bool {
        false
    }
    fn report(&mut self, r: &Report) {
        self.seen.lock().unwrap().reports.push(r.clone());
    }
}
use crate::hand::Pointer;
fn press(x: f64, y: f64, down: bool) -> Pointer {
    Pointer { at: v(X as f64 + x, y), down, cancel: false }
}
/// zieht `seconds` lang nach rechts
fn pull(seconds: f64) -> impl FnMut(f64) -> Pointer + Send {
    move |t| press(100.0 + 300.0 * t.min(seconds), 70.0, t < seconds)
}
const ALL: Options = Options { wobble: true, genie: true, burn: true, radius: 8.0, shadow: true };

fn worker(w: &Window, path: impl FnMut(f64) -> Pointer + Send + 'static) -> (Worker, Arc<Mutex<Seen>>) {
    let seen = Arc::<Mutex<Seen>>::default();
    let mut k = Worker::new(w.0, Box::new(Script { path, start: None, seen: seen.clone() }), Arc::default());
    k.options = ALL;
    k.warm();
    assert!(k.layer.is_some(), "Ebene fehlt: {:?}", system::obstacle());
    (k, seen)
}
fn hidden(k: &Worker) -> bool {
    k.layer.as_ref().is_none_or(|l| l.windows().iter().all(|h| !visible(*h)))
}

#[test]
fn ein_klick_ohne_bewegung_zeigt_gar_nichts() {
    let w = Window::new();
    // zittert um 2 Pixel
    let (mut k, seen) = worker(&w, |t| press(100.0 + (t * 90.0).sin() * 2.0, 70.0, t < 0.3));
    let before = w.at();
    let h = [k.layer.as_ref().unwrap().windows()[0].0 as isize, w.0.0 as isize];
    let end = Arc::new(AtomicBool::new(false));
    let e = end.clone();
    let watch = std::thread::spawn(move || {
        let mut shown = false;
        while !e.load(SeqCst) {
            shown |= visible(HWND(h[0] as _)) || cloaked(HWND(h[1] as _));
            std::thread::sleep(Duration::from_millis(1));
        }
        shown
    });
    k.handle(Order::Drag);
    end.store(true, SeqCst);
    assert!(!watch.join().unwrap(), "Ebene oder Tarnung zu sehen");
    let s = seen.lock().unwrap();
    assert!(s.reports[0].photographed > 0.0 && s.reports[0].cloaked == 0.0, "Foto entsteht schon beim Drücken");
    assert_eq!((s.native, w.at()), (0, before));
}

#[test]
fn ziehen_endet_genau_an_der_letzten_stelle_des_zeigers() {
    let w = Window::new();
    let before = w.at();
    // Sprung zwischen letzter Abfrage und Loslassen
    let mut n = 0;
    let (mut k, seen) = worker(&w, move |_| {
        n += 1;
        if n < 5 { press(100.0, 70.0, true) } else if n < 40 { press(110.0, 70.0, true) } else { press(140.0, 95.0, false) }
    });
    k.handle(Order::Drag);
    let after = w.at();
    assert_eq!((after.x - before.x, after.y - before.y, after.w, after.h), (40.0, 25.0, before.w, before.h));
    assert!(!cloaked(w.0) && hidden(&k));
    let s = seen.lock().unwrap();
    let r = &s.reports[0];
    println!("Loslassen bis echtes Fenster {:.0} ms", (r.revealed - r.released) * 1000.0);
    assert!(r.revealed > r.released && r.revealed - r.released < 0.85, "{}", r.revealed - r.released);
    assert_eq!(s.native, 0);
}

#[test]
fn esc_bringt_das_fenster_zurueck() {
    let w = Window::new();
    let before = w.at();
    let (mut k, _) = worker(&w, |t| Pointer { cancel: t > 0.2, ..press(100.0 + 400.0 * t, 70.0, true) });
    k.handle(Order::Drag);
    assert_eq!(w.at(), before);
}

#[test]
fn ein_klick_ins_schwingende_fenster_beendet_es_und_kommt_an() {
    let w = Window::new();
    let (mut k, seen) = worker(&w, pull(0.25));
    let catch = k.layer.as_ref().unwrap().windows()[1].0 as isize;
    let click = std::thread::spawn(move || {
        let h = HWND(catch as _);
        while !visible(h) {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(50));
        let mut p = POINT::default();
        unsafe {
            let _ = ClientToScreen(h, &mut p);
            PostMessageW(Some(h), WM_LBUTTONDOWN, WPARAM(1), LPARAM(20 << 16 | 30)).unwrap();
        }
        (now(), v(p.x as f64 + 30.0, p.y as f64 + 20.0))
    });
    k.handle(Order::Drag);
    let (when, at) = click.join().unwrap();
    let s = seen.lock().unwrap();
    assert_eq!(s.clicks, [Click { at, right: false }]);
    assert!(s.reports[0].revealed - when < 0.25, "erst nach {} s", s.reports[0].revealed - when);
}

#[test]
fn verlust_der_grafikkarte_beim_ziehen_uebergibt_an_windows_und_legt_die_ebene_neu_an() {
    let w = Window::new();
    let before = w.at();
    let (mut k, seen) = worker(&w, pull(1.0));
    k.layer.as_mut().unwrap().break_after = Some(20);
    k.handle(Order::Drag);
    assert!(!cloaked(w.0));
    assert_eq!(seen.lock().unwrap().native, 1);
    let moved = w.at().x - before.x;
    assert!(moved > 5.0, "Fenster springt an den alten Platz zurück ({moved})");
    assert!(k.layer.is_some() && k.faults == 1, "keine neue Ebene");
    // Immer wieder kaputt: Schluss, und Velo erfährt den Grund
    for _ in 0..2 {
        k.layer.as_mut().unwrap().break_after = Some(0);
        k.handle(Order::Minimize(None));
        unsafe { let _ = ShowWindow(w.0, SW_SHOWNOACTIVATE); }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(k.layer.is_none());
    let (rest, broken) = *k.shared.rest.lock().unwrap();
    assert_eq!(reason(rest, broken), Some(Reason::Graphics));
}

#[test]
fn bei_last_zieht_windows_weiter_und_der_effekt_pausiert() {
    let w = Window::new();
    let mut n = 0;
    // Der Zeiger liefert langsam: wie eine Grafikkarte, die hängt
    let (mut k, seen) = worker(&w, move |t| {
        n += 1;
        if n > 12 { std::thread::sleep(Duration::from_millis(45)) }
        press(100.0 + 300.0 * t, 70.0, t < 3.0)
    });
    k.handle(Order::Drag);
    assert!(!cloaked(w.0) && hidden(&k));
    assert_eq!(seen.lock().unwrap().native, 1);
    let r = *k.shared.rest.lock().unwrap();
    assert_eq!(reason(r.0, r.1), Some(Reason::Busy));
    // In der Pause läuft alles ohne Effekt
    k.handle(Order::Drag);
    let s = seen.lock().unwrap();
    assert_eq!((s.native, s.reports.len()), (2, 1));
}

#[test]
fn ausgeschaltet_oder_ohne_ebene_macht_windows_alles_selbst() {
    let w = Window::new();
    let (mut k, seen) = worker(&w, |_| press(100.0, 70.0, true));
    k.handle(Order::Set(Options { wobble: false, ..ALL }));
    k.handle(Order::Drag);
    assert_eq!(seen.lock().unwrap().native, 1);
    k.handle(Order::Set(Options::default()));
    assert!(k.layer.is_none(), "ohne Effekte kein Speicher");
    k.handle(Order::Minimize(None));
    std::thread::sleep(Duration::from_millis(100));
    assert!(unsafe { IsIconic(w.0).as_bool() });
    k.handle(Order::Restore(None, Box::new(|| {})));
    assert!(unsafe { !IsIconic(w.0).as_bool() });
    k.handle(Order::Close(Box::new(|| {})));
    assert!(!visible(w.0));
    assert!(seen.lock().unwrap().reports.is_empty());
}

#[test]
fn haengende_oberflaeche_macht_das_fenster_nicht_dauerhaft_unsichtbar() {
    let w = Window::new();
    let (mut k, _) = worker(&w, pull(0.4));
    let raw = w.0.0 as isize;
    let later = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(3000));
        cloaked(HWND(raw as _))
    });
    let begin = std::thread::spawn({
        let raw = w.0.0 as isize;
        move || {
            std::thread::sleep(Duration::from_millis(200));
            unsafe { PostMessageW(Some(HWND(raw as _)), WM_APP, WPARAM(4500), LPARAM(0)).unwrap() };
        }
    });
    k.handle(Order::Drag);
    begin.join().unwrap();
    assert!(!later.join().unwrap(), "nach 3 s Hängen noch unsichtbar");
    assert!(!cloaked(w.0) && hidden(&k));
    w.hang(0);
}

#[test]
fn geschlossenes_fenster_beim_ziehen_raeumt_die_ebene_weg() {
    let w = Window::new();
    let raw = w.0.0 as isize;
    let mut n = 0;
    let (mut k, _) = worker(&w, move |t| {
        n += 1;
        if n == 20 {
            unsafe { let _ = PostMessageW(Some(HWND(raw as _)), GONE, WPARAM(0), LPARAM(0)); }
        }
        press(100.0 + 100.0 * t, 70.0, t < 2.0)
    });
    k.handle(Order::Drag);
    assert!(hidden(&k) && k.layer.is_some() && k.faults == 0);
}

#[test]
fn nimmt_das_fenster_eine_andere_groesse_an_endet_das_bild_genau_dort() {
    let w = Window::new();
    unsafe { SetWindowPos(w.0, None, 0, 0, 200, 150, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE).unwrap() };
    let (mut k, _) = worker(&w, pull(0.1));
    MINIMUM.store(true, SeqCst);
    k.handle(Order::Drag);
    MINIMUM.store(false, SeqCst);
    let real = w.at();
    let (a, z) = k.layer.as_ref().unwrap().corners();
    assert!(real.w > 300.0, "{real:?}");
    for (is, want) in [(a[0], real.x), (a[1], real.y), (z[0], real.x + real.w), (z[1], real.y + real.h)] {
        assert!((is as f64 - want).abs() < 0.6, "Ebene {is}, Fenster {want}");
    }
}

#[test]
fn selbst_angedocktes_bekommt_beim_losziehen_seine_alte_groesse() {
    let w = Window::new();
    let (mut k, _) = worker(&w, pull(0.4));
    let at = w.at();
    k.docked = Some(Docked { at, size: (500.0, 260.0) });
    k.handle(Order::Drag);
    let r = w.at();
    assert_eq!((r.w, r.h), (500.0, 260.0));
    // Der Zeiger ist noch darin
    assert!(r.contains(v(X as f64 + 220.0, 70.0)), "{r:?}");
    assert!(k.docked.is_none());
}

#[test]
fn flaschengeist_minimiert_wirklich_und_bringt_das_fenster_genau_zurueck() {
    let w = Window::new();
    let before = w.at();
    let (mut k, seen) = worker(&w, |_| press(0.0, 0.0, false));
    let to = Rect { x: X as f64 + 100.0, y: 900.0, w: 44.0, h: 36.0 };
    k.handle(Order::Minimize(Some(to)));
    assert!(unsafe { IsIconic(w.0).as_bool() } && !cloaked(w.0) && hidden(&k) && k.bottle.is_some());
    let done = Arc::new(AtomicBool::new(false));
    let d = done.clone();
    k.handle(Order::Restore(None, Box::new(move || d.store(true, SeqCst))));
    assert!(visible(w.0) && hidden(&k) && done.load(SeqCst));
    assert_eq!(w.at(), before);
    assert_eq!(seen.lock().unwrap().reports.iter().map(|r| r.kind).collect::<Vec<_>>(), ["minimize", "restore"]);
}

#[test]
fn verbrennen_versteckt_wirklich_und_meldet_sich_auch_bei_einem_fehler() {
    let w = Window::new();
    let (mut k, seen) = worker(&w, |_| press(0.0, 0.0, false));
    for broken in [false, true] {
        k.layer.as_mut().unwrap().break_after = broken.then_some(5);
        let (done, raw) = (Arc::new(AtomicBool::new(false)), w.0.0 as isize);
        let d = done.clone();
        k.handle(Order::Close(Box::new(move || d.store(!unsafe { IsWindowVisible(HWND(raw as _)).as_bool() }, SeqCst))));
        assert!(done.load(SeqCst), "beim Bescheid muss es schon versteckt sein");
        assert!(!cloaked(w.0) && hidden(&k));
        if !broken {
            let s = seen.lock().unwrap();
            let r = &s.reports[0];
            assert!((0.85..1.15).contains(&(r.done - r.cloaked)), "{}", r.done - r.cloaked);
        }
        unsafe { let _ = ShowWindow(w.0, SW_SHOWNA); }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn speicher_wird_nach_ruhe_frei() {
    let w = Window::new();
    let (mut k, _) = worker(&w, |_| press(0.0, 0.0, false));
    k.handle(Order::Minimize(None));
    let t = Instant::now();
    let wait = k.tidy(t).unwrap();
    assert!(wait <= BUFFERS && k.layer.as_ref().unwrap().has_buffers() && k.bottle.is_some());
    let wait = k.tidy(t + Duration::from_secs(5)).unwrap();
    assert!(!k.layer.as_ref().unwrap().has_buffers() && k.bottle.is_some());
    assert!(wait > Duration::from_secs(290) && wait <= Duration::from_secs(300));
    assert_eq!(k.tidy(t + Duration::from_secs(301)), None);
    assert!(k.bottle.is_none());
}

#[test]
fn neue_bildschirmgroesse_wird_vor_dem_naechsten_zug_uebernommen() {
    let w = Window::new();
    let (mut k, _) = worker(&w, |_| press(0.0, 0.0, false));
    let l = k.layer.as_mut().unwrap();
    l.fake_size((800, 600));
    assert_eq!(l.buffer_size(), system::desktop().1);
}

#[test]
fn der_dienst_blockiert_nie_und_endet_sauber() {
    let w = Window::new();
    let seen = Arc::<Mutex<Seen>>::default();
    let e = Effects::with_hand(w.0, Box::new(Script { path: pull(0.3), start: None, seen: seen.clone() })).unwrap();
    let t = Instant::now();
    e.set(ALL);
    e.drag();
    let (tx, rx) = mpsc::channel();
    e.close(move || tx.send(()).unwrap());
    let s = e.status();
    assert!(t.elapsed() < Duration::from_millis(100), "{:?}", t.elapsed());
    assert!(s.available, "{s:?}");
    rx.recv_timeout(Duration::from_secs(6)).unwrap();
    assert!(!visible(w.0) && !cloaked(w.0));
    assert_eq!(seen.lock().unwrap().reports.len(), 2);
    drop(e);
}

#[test]
fn viele_zuege_sammeln_nichts_an() {
    let w = Window::new();
    let n = Arc::new(AtomicUsize::new(0));
    let c = n.clone();
    // je Zug: drücken, 10 Pixel weiter, loslassen
    let (mut k, _) = worker(&w, move |_| {
        let i = c.fetch_add(1, SeqCst);
        press(if i == 0 { 100.0 } else { 110.0 }, 70.0, i < 8)
    });
    let count = || unsafe {
        let mut n = 0;
        GetProcessHandleCount(GetCurrentProcess(), &mut n).unwrap();
        (n, GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS), GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS))
    };
    let round = |k: &mut Worker| {
        n.store(0, SeqCst);
        k.handle(Order::Drag);
        k.layer.as_mut().unwrap().free().unwrap();
    };
    for _ in 0..4 { round(&mut k) }
    std::thread::sleep(Duration::from_millis(800));
    let a = count();
    for _ in 0..10 { round(&mut k) }
    std::thread::sleep(Duration::from_millis(800));
    let b = count();
    println!("Handles/GDI/USER {a:?} -> {b:?}");
    assert!(b.0 <= a.0 + 6 && b.1 <= a.1 + 1 && b.2 <= a.2 + 1, "{a:?} -> {b:?}");
}

#[test]
fn ausschalten_beendet_auch_einen_laufenden_effekt() {
    let w = Window::new();
    let seen = Arc::<Mutex<Seen>>::default();
    let hand = |seconds| Box::new(Script { path: pull(seconds), start: None, seen: seen.clone() });
    // Mitten im Ziehen: Windows zieht weiter, das Fenster ist sofort wieder echt
    let e = Effects::with_hand(w.0, hand(5.0)).unwrap();
    e.set(ALL);
    e.drag();
    let t = Instant::now();
    while !cloaked(w.0) && t.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(cloaked(w.0));
    drop(e);
    let t = Instant::now();
    // `seen` gehört noch dem Test, dem Drehbuch hier und bis zu seinem Ende dem Thread
    while Arc::strong_count(&seen) > 1 && t.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(t.elapsed() < Duration::from_millis(600), "{:?}", t.elapsed());
    assert!(visible(w.0) && seen.lock().unwrap().native == 1);
    // Mitten im Verbrennen: versteckt und Bescheid gegeben, nur früher
    let e = Effects::with_hand(w.0, hand(0.0)).unwrap();
    let (tx, rx) = mpsc::channel();
    e.set(ALL);
    e.close(move || tx.send(()).unwrap());
    let t = Instant::now();
    while !cloaked(w.0) && t.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(e);
    let t = Instant::now();
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(t.elapsed() < Duration::from_millis(400), "{:?}", t.elapsed());
    assert!(!visible(w.0) && !cloaked(w.0));
}

/// Landet kurz auf dem echten Bildschirm, sonst gibt es keine Taskleiste
#[test]
#[ignore = "zeigt kurz ein Fenster"]
fn in_der_taskleiste_losgelassen_bleibt_die_titelleiste_erreichbar() {
    let w = Window::new();
    let s = system::screen(v(500.0, 500.0)).unwrap();
    let low = s.full.y + s.full.h - 1.0;
    let (mut k, _) = worker(&w, move |t| if t < 0.2 { press(100.0, 70.0, true) } else { Pointer { at: v(500.0, low), down: t < 0.4, cancel: false } });
    k.handle(Order::Drag);
    let r = w.at();
    println!("Fenster oben bei {}, Taskleiste ab {}", r.y, s.work.y + s.work.h);
    assert!(r.y + 30.0 < s.work.y + s.work.h && r.x > s.full.x, "{r:?}");
}
