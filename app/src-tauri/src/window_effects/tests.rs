use std::sync::atomic::AtomicU32;
use std::time::Instant;

use tauri::test::{mock_context, noop_assets};
use tauri::utils::config::Color;
use tauri::{WebviewUrl, WebviewWindowBuilder, Wry};
use velo_effects::{Click, Hand, Pointer, V, now};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, GetWindowRect, MSG, PostMessageW, PostThreadMessageW, SW_SHOWNOACTIVATE, WM_QUIT,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::w;

use super::*;
use crate::appearance::live_tests::Shot;

const NONE: Look3 = Look3(false, false, false);

/// Wackeln, Flaschengeist, Verbrennen
#[derive(Clone, Copy)]
struct Look3(bool, bool, bool);
impl Look3 {
    fn look(self) -> Look {
        Look { wobble: self.0, genie: self.1, burn: self.2, ..Look::default() }
    }
    fn options(self) -> Options {
        Options { wobble: self.0, genie: self.1, burn: self.2, ..Options::default() }
    }
}

#[test]
fn der_letzte_wunsch_gewinnt() {
    use Wish::*;
    // Waehrend es brennt, holt der Nutzer Velo aus dem Tray
    assert_eq!(after(Hide, Show, false, false), Some(Show));
    assert_eq!(after(Hide, Hide, false, false), Some(Hide));
    // Waehrend es auftaucht, klickt er auf das X: Das Schliessen kommt noch und raeumt selbst auf
    assert_eq!(after(Show, Hide, false, true), None);
    assert_eq!(after(Show, Minimize, false, true), None);
}

#[test]
fn ein_verspaeteter_effekt_versteckt_nichts_und_stiehlt_keinen_fokus() {
    assert_eq!(after(Wish::Hide, Wish::Show, true, false), Some(Wish::Show));
    assert_eq!(after(Wish::Hide, Wish::Show, true, true), None);
    assert_eq!(after(Wish::Show, Wish::Show, true, true), None);
}

/// Eigenes Fenster links ausserhalb aller Bildschirme
struct Outside(isize, u32);
impl Outside {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || unsafe {
            let h = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP, -6000, 60, 300, 200, None, None, None, None).unwrap();
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            tx.send((h.0 as isize, windows_sys::Win32::System::Threading::GetCurrentThreadId())).unwrap();
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                DispatchMessageW(&m);
            }
            let _ = DestroyWindow(h);
        });
        let (h, thread) = rx.recv().unwrap();
        Outside(h, thread)
    }
}
impl Drop for Outside {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.1, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

/// Zeiger nach Drehbuch. `life` gehoert dem Effekt-Thread bis zu dessen Ende.
struct Script {
    start: Option<f64>,
    from: V,
    seconds: f64,
    native: Arc<AtomicU32>,
    _life: Arc<()>,
}
impl Hand for Script {
    fn pointer(&mut self) -> Pointer {
        let t = now() - *self.start.get_or_insert(now());
        let at = V { x: self.from.x + 160.0 * (t * 3.0).sin(), y: self.from.y + 50.0 * (t * 2.0).sin() };
        Pointer { at, down: t < self.seconds, cancel: false }
    }
    fn native_drag(&mut self) {
        self.native.fetch_add(1, SeqCst);
    }
    fn click(&mut self, _: HWND, _: Click) {}
    fn activate(&self) -> bool {
        false
    }
}

/// Lebenszeichen des Effekt-Threads und wie oft Windows weiterziehen sollte
#[derive(Clone, Default)]
struct Probe {
    life: Arc<()>,
    native: Arc<AtomicU32>,
    drag: Arc<Mutex<(f64, f64, f64)>>,
}
impl Probe {
    fn begin(&self) -> Box<dyn Fn(HWND) -> std::io::Result<Effects> + Send> {
        let p = self.clone();
        // Der Klon in `begin` selbst zaehlt als einer
        Box::new(move |h| {
            let (x, y, seconds) = *p.drag.lock().unwrap();
            Effects::with_hand(h, Box::new(Script { start: None, from: V { x, y }, seconds, native: p.native.clone(), _life: p.life.clone() }))
        })
    }
    fn threads(&self) -> usize {
        Arc::strong_count(&self.life) - 2
    }
}

fn until(limit: u64, what: &str, f: impl Fn() -> bool) -> Duration {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_millis(limit), "nach {limit} ms: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
    t.elapsed()
}

#[test]
fn ohne_schalter_gibt_es_keinen_thread_und_jeder_startet_nur_seinen() {
    let (w, p) = (Outside::new(), Probe::default());
    let mut s = Stage { window: w.0, begin: p.begin(), ..Stage::default() };
    s.set(NONE.options());
    assert!(s.effects.is_none() && !s.used && p.threads() == 0);
    for (on, wobble, genie, burn) in [(Look3(true, false, false), true, false, false), (Look3(false, true, false), false, true, false), (Look3(false, false, true), false, false, true)] {
        s.set(on.options());
        assert_eq!((s.options.wobble, s.options.genie, s.options.burn), (wobble, genie, burn));
        assert_eq!(p.threads(), 0, "erst beim ersten Gebrauch");
    }
}

#[test]
fn ausschalten_beendet_den_thread_sofort_und_ohne_neustart() {
    let (w, p) = (Outside::new(), Probe::default());
    let mut s = Stage { window: w.0, begin: p.begin(), ..Stage::default() };
    for _ in 0..2 {
        s.set(Look3(true, true, true).options());
        assert!(s.engine().is_some() && s.engine().is_some());
        assert_eq!(p.threads(), 1);
        // Einer bleibt an, also auch der Thread
        s.set(Look3(false, false, true).options());
        assert!(s.effects.is_some());
        s.set(NONE.options());
        assert!(s.effects.is_none());
        println!("frei nach {:?}", until(3000, "Thread endet", || p.threads() == 0));
    }
}

#[test]
fn ohne_start_bleibt_alles_beim_gewohnten() {
    let mut s = Stage { window: 1, begin: Box::new(|_| Err(std::io::Error::other("voll"))), ..Stage::default() };
    s.set(Look3(true, true, true).options());
    assert!(s.engine().is_none() && !s.used);
}

fn cloaked(h: HWND) -> bool {
    let mut c = 0u32;
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut c).cast(), 4) }.unwrap();
    c != 0
}
fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && !cloaked(h) }
}
fn rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r) }.unwrap();
    r
}

/// Alle Wege an einem echten Tauri-Fenster, vor einer eigenen Flaeche, zusammen unter 45 s.
/// Mauszeiger und Fokus bleiben unberuehrt. Mit VELO_FORM_BILDER entstehen Bilder davon.
/// `cargo test -p velo --lib -- --ignored --nocapture --test-threads=1 window_effects`
#[test]
#[ignore = "oeffnet kurz ein Fenster"]
fn alle_wege_am_echten_fenster() {
    let dir = tempfile::tempdir().unwrap();
    let mut context = mock_context::<Wry, _>(noop_assets());
    context.config_mut().identifier = "com.velo.effektprobe".into();
    let app = tauri::Builder::<Wry>::default()
        .any_thread()
        .on_window_event(|w, e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                super::super::close(w);
            }
        })
        .build(context)
        .unwrap();
    let data = dir.path().to_path_buf();
    let open = |label: &str, title: &str, at: f64, w: f64, h: f64, color| {
        WebviewWindowBuilder::new(&app, label, WebviewUrl::External("about:blank".parse().unwrap()))
            .title(title)
            .data_directory(data.clone())
            .decorations(false)
            .background_color(color)
            .inner_size(w, h)
            .position(at, at)
            .always_on_top(true)
            .focused(false)
            .skip_taskbar(true)
            .build()
            .unwrap()
    };
    let plate = open("platte", "Effektprobe Grund", 100.0, 900.0, 640.0, Color(38, 42, 52, 255));
    let main = open("main", "Effektprobe", 240.0, 560.0, 360.0, Color(28, 60, 130, 255));
    let result = Arc::new(Mutex::new(None));
    let (handle, out) = (app.handle().clone(), result.clone());
    std::thread::spawn(move || {
        let h = handle.clone();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || steps(&h, &plate, &main)));
        *out.lock().unwrap() = Some(r.is_ok());
        handle.exit(0);
    });
    app.run_return(|_, _| {});
    assert_eq!(*result.lock().unwrap(), Some(true));
}

fn steps(app: &tauri::AppHandle, plate: &tauri::WebviewWindow, main: &tauri::WebviewWindow) {
    let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
    let (h, ground) = (main.hwnd().unwrap(), plate.hwnd().unwrap());
    let shot = |name: &str| Shot::take(rect(ground)).save(name);
    let post = |command: u32| unsafe { PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(command as usize), LPARAM(0)) }.unwrap();
    let begun = Instant::now();
    wait(900);
    main.eval("document.body.innerHTML='<h1>Velo Effektprobe</h1><p>Archiv.part1.rar</p><p>Archiv.part2.rar</p>';document.body.style.cssText='margin:0;padding:24px;height:100vh;color:white;font-family:Segoe UI;background:linear-gradient(150deg,#2f6fe0,#122a66)'").unwrap();
    wait(400);
    let home = rect(h);

    // Ab Werk: kein Thread, `show` verweist auf den gewohnten Weg
    let p = Probe::default();
    start(app, &NONE.look());
    with(|s| s.begin = p.begin());
    assert!(!drag() && !minimize() && !show());
    main.close().unwrap();
    until(1000, "ohne Effekt sofort versteckt", || !visible(h));
    assert!(!cloaked(h) && p.threads() == 0);
    main.show().unwrap();
    until(1000, "ohne Effekt wieder da", || visible(h));

    // Verbrennen, zweimal, danach jedes Mal aus dem Tray zurueck
    switch(&Look3(false, false, true).look());
    for round in 0..2 {
        main.close().unwrap();
        until(2000, "brennt", || cloaked(h));
        for (i, ms) in [150, 250, 250].into_iter().enumerate() {
            wait(ms);
            if round == 0 {
                shot(&format!("feuer-{i}"));
            }
        }
        let t = until(2500, "nach dem Feuer versteckt", || !unsafe { IsWindowVisible(h) }.as_bool() && !cloaked(h));
        println!("Feuer {round}: Rest {t:?}");
        until(1000, "tao weiss es auch", || !main.is_visible().unwrap());
        assert_eq!(p.threads(), 1);
        assert!(show());
        until(2000, "aus dem Tray zurueck", || visible(h) && main.is_visible().unwrap());
        assert_eq!(rect(h), home);
        wait(300);
    }
    shot("zurueck");

    // Mitten im Feuer wieder geholt: Am Ende ist es da
    main.close().unwrap();
    until(2000, "brennt", || cloaked(h));
    assert!(show());
    wait(1600);
    assert!(visible(h) && main.is_visible().unwrap());

    // Mitten im Feuer ausgeschaltet: sofort fertig, Thread weg, und der gewohnte Weg holt es zurueck
    main.close().unwrap();
    until(2000, "brennt", || cloaked(h));
    switch(&NONE.look());
    println!("Feuer abgeschaltet nach {:?}", until(600, "Feuer endet sofort", || !cloaked(h) && p.threads() == 0));
    wait(100);
    assert!(!visible(h) && show());
    until(1000, "zurueck ohne Thread", || visible(h));
    assert_eq!(p.threads(), 0);

    // Wackeln: Das Fenster landet genau unter dem Zeiger
    let (x, y) = (home.left as f64 + 200.0, home.top as f64 + 15.0);
    *p.drag.lock().unwrap() = (x, y, 1.2);
    switch(&Look3(true, false, false).look());
    assert!(drag());
    until(2000, "wackelt", || cloaked(h));
    wait(500);
    shot("wackeln");
    until(4000, "nach dem Ziehen echt", || visible(h));
    let moved = rect(h);
    println!("gezogen um {} / {}", moved.left - home.left, moved.top - home.top);
    assert_ne!(moved, home);
    // Beim Ziehen ausgeschaltet
    switch(&NONE.look());
    until(2000, "Thread weg", || p.threads() == 0);
    *p.drag.lock().unwrap() = (moved.left as f64 + 200.0, moved.top as f64 + 15.0, 4.0);
    switch(&Look3(true, false, false).look());
    assert!(drag());
    until(2000, "wackelt", || cloaked(h));
    wait(200);
    switch(&NONE.look());
    println!("Wackeln abgeschaltet nach {:?}", until(600, "Bewegung endet sofort", || visible(h) && p.threads() == 0));
    assert_eq!(p.native.load(SeqCst), 1, "Windows zieht weiter");
    assert!(!drag());

    // Flaschengeist ueber die Befehle, die ein Klick auf das Taskleistensymbol schickt
    main.set_position(tauri::PhysicalPosition::new(home.left, home.top)).unwrap();
    *p.drag.lock().unwrap() = (0.0, 0.0, 0.0);
    switch(&Look3(false, true, false).look());
    wait(200);
    for _ in 0..2 {
        post(SC_MINIMIZE);
        until(2500, "fliesst", || cloaked(h));
        wait(180);
        shot("flaschengeist");
        until(2500, "minimiert", || unsafe { IsIconic(h) }.as_bool() && !cloaked(h));
        assert!(main.is_minimized().unwrap());
        wait(150);
        post(SC_RESTORE);
        until(2500, "wieder da", || visible(h));
        wait(400);
        assert_eq!(rect(h), home);
    }
    // In den Tray und zurueck: ohne Feuer, aber mit Flug
    main.close().unwrap();
    until(2500, "im Tray", || !visible(h) && !main.is_visible().unwrap());
    assert!(show());
    until(3000, "aus dem Tray geflogen", || visible(h) && main.is_visible().unwrap());
    wait(400);

    // Ausgeschaltet gehen dieselben Befehle ohne Effekt und ohne eigene Nachrichtenfunktion
    switch(&NONE.look());
    until(2000, "Thread weg", || p.threads() == 0);
    post(SC_MINIMIZE);
    until(1000, "minimiert", || unsafe { IsIconic(h) }.as_bool());
    assert!(!cloaked(h));
    post(SC_RESTORE);
    until(1000, "zurueck", || visible(h));

    // Haengt der Effekt-Thread, kommt das Fenster trotzdem
    switch(&Look3(false, false, true).look());
    with(|s| {
        s.begin = Box::new(|h| Effects::with_hand(h, Box::new(Stuck)));
        s.options.wobble = true;
    });
    assert!(drag());
    wait(100);
    main.close().unwrap();
    until(7000, "Schliessen trotz haengendem Effekt", || !visible(h));
    assert!(show());
    until(2000, "Zeigen trotz haengendem Effekt", || visible(h));
    println!("sichtbar insgesamt {:?}", begun.elapsed());
}

/// Bleibt bei der ersten Abfrage stehen
struct Stuck;
impl Hand for Stuck {
    fn pointer(&mut self) -> Pointer {
        std::thread::sleep(Duration::from_secs(60));
        Pointer { at: V { x: 0.0, y: 0.0 }, down: false, cancel: true }
    }
    fn native_drag(&mut self) {}
    fn click(&mut self, _: HWND, _: Click) {}
    fn activate(&self) -> bool {
        false
    }
}
