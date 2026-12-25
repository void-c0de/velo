//! Verbindet Velos Fenster mit `velo-effects`.
//!
//! Damit das Fenster nie unsichtbar haengen bleibt:
//! 1. `Wish` merkt sich, was zuletzt gewuenscht war. Jeder Effekt endet in `settle`, dort gewinnt dieser Wunsch.
//! 2. `settle` laeuft auch, wenn der Auftrag verloren geht (`Settle::drop`) oder der Effekt haengt (nach `LIMIT`).
//! 3. `reveal` prueft bei Windows selbst nach, denn tao merkt sich die Sichtbarkeit getrennt.
//!
//! Der Haupt-Thread wartet nie auf den Effekt-Thread, und unter der Sperre von `STAGE` wird nie ein Fenster angefasst.

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::Duration;

use tauri::Manager as _;
use velo_core::Look;
use velo_effects::{Effects, Options, Reason};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    IsIconic, IsWindowVisible, SC_MINIMIZE, SC_RESTORE, SW_HIDE, SW_RESTORE, SW_SHOW, ShowWindow, WM_NCDESTROY, WM_SYSCOMMAND,
};

use super::Available;
use crate::logbook;

/// Laenger dauert kein Effekt, auch nicht, wenn er noch auf einen anderen wartet.
const LIMIT: Duration = Duration::from_secs(5);
/// So lange wartet der Effekt-Thread, bis der Haupt-Thread aufgeraeumt hat
const HANDOVER: Duration = Duration::from_secs(1);
/// Kennung der eigenen Nachrichtenfunktion
const HOOK: usize = 0x5645_4c4f;

/// Was mit dem Fenster zuletzt geschehen sollte
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wish {
    Show,
    Hide,
    Minimize,
}

/// Was zu tun ist, wenn `done` vorbei ist. `late`: Es ist schon einmal aufgeraeumt worden, dann nur noch das Noetigste.
fn after(done: Wish, latest: Wish, late: bool, visible: bool) -> Option<Wish> {
    match (done, latest) {
        // Ein spaeter Effekt darf ein gezeigtes Fenster nicht verstecken, aber auch nicht noch einmal nach vorn holen
        (_, Wish::Show) => (!late || !visible).then_some(Wish::Show),
        (Wish::Hide, Wish::Hide) => Some(Wish::Hide),
        _ => None,
    }
}

struct Stage {
    app: Option<tauri::AppHandle>,
    window: isize,
    options: Options,
    effects: Option<Arc<Effects>>,
    /// Es gab schon einen Effekt, das Fenster kann also anders stehen, als tao glaubt.
    used: bool,
    wish: Wish,
    told: Option<Reason>,
    /// Startet den Effekt-Thread. Tests setzen hier ihren eigenen Zeiger ein.
    begin: Box<dyn Fn(HWND) -> std::io::Result<Effects> + Send>,
}

impl Default for Stage {
    fn default() -> Self {
        let begin = Box::new(|h| Effects::start(h, native_drag));
        Stage { app: None, window: 0, options: Options::default(), effects: None, used: false, wish: Wish::Show, told: None, begin }
    }
}

impl Stage {
    fn hwnd(&self) -> HWND {
        HWND(self.window as _)
    }

    fn set(&mut self, options: Options) {
        if self.options == options {
            return;
        }
        self.options = options;
        if !(options.wobble || options.genie || options.burn) {
            // Beendet eine laufende Bewegung und danach den Thread samt Grafikgeraet und Speicher
            self.effects = None;
        } else if let Some(e) = &self.effects {
            e.set(options);
        }
    }

    /// Effekt-Thread, beim ersten Mal wird er gestartet.
    fn engine(&mut self) -> Option<Arc<Effects>> {
        if self.effects.is_none() && self.window != 0 {
            match (self.begin)(self.hwnd()) {
                Ok(e) => {
                    e.set(self.options);
                    self.used = true;
                    self.effects = Some(Arc::new(e));
                }
                Err(e) => logbook::error("Effekte", format!("Kein Start: {e}")),
            }
        }
        self.effects.clone()
    }
}

static STAGE: Mutex<Option<Stage>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Stage>> {
    STAGE.lock().unwrap_or_else(|e| e.into_inner())
}
fn with<T>(f: impl FnOnce(&mut Stage) -> T) -> T {
    f(lock().get_or_insert_default())
}
fn app() -> Option<tauri::AppHandle> {
    with(|s| s.app.clone())
}

pub fn start(app: &tauri::AppHandle, look: &Look) {
    let window = app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map_or(0, |h| h.0 as isize);
    with(|s| {
        s.app = Some(app.clone());
        s.window = window;
    });
    switch(look);
}

pub fn switch(look: &Look) {
    let (app, genie) = with(|s| {
        s.set(Options { wobble: look.wobble, genie: look.genie, burn: look.burn, ..s.options });
        (s.app.clone(), s.options.genie)
    });
    if let Some(app) = app {
        let _ = app.run_on_main_thread(move || hook(genie));
    }
}

pub fn shape(radius: f64, shadow: bool) {
    with(|s| s.set(Options { radius, shadow, ..s.options }));
}

pub fn available() -> Available {
    let running = with(|s| s.effects.clone());
    let status = running.map_or_else(velo_effects::status, |e| e.status());
    Available { available: status.available, reason: status.reason.map(|r| r.to_string()) }
}

/// Schreibt einmal ins Protokoll, warum ein Effekt ausfaellt. Laeuft im Effekt-Thread.
fn note() {
    let Some(effects) = with(|s| s.effects.clone()) else { return };
    let reason = effects.status().reason;
    if with(|s| std::mem::replace(&mut s.told, reason) != reason)
        && let Some(r) = reason
    {
        logbook::info("Effekte", r.to_string());
    }
}

/// Effekt-Thread holen, wenn `on` zutrifft, und den neuen Wunsch merken
fn engine(on: impl Fn(&Options) -> bool, wish: Option<Wish>) -> Option<Arc<Effects>> {
    with(|s| {
        s.wish = wish.unwrap_or(s.wish);
        on(&s.options).then(|| s.engine()).flatten()
    })
}

/// Der Effekt gibt ab, Windows zieht das Fenster weiter.
fn native_drag() {
    if let Some(w) = app().and_then(|a| a.get_webview_window("main")) {
        let _ = w.start_dragging();
    }
    note();
}

pub fn drag() -> bool {
    engine(|o| o.wobble, None).map(|e| e.drag()).is_some()
}

pub fn minimize() -> bool {
    engine(|o| o.genie, Some(Wish::Minimize)).map(|e| e.minimize(None)).is_some()
}

pub fn close() -> bool {
    // Der Flaschengeist merkt sich hier das Bild fuer den Rueckweg aus dem Tray
    engine(|o| o.burn || o.genie, Some(Wish::Hide)).map(|e| e.close(Settle::new(Wish::Hide).finish())).is_some()
}

pub fn show() -> bool {
    let (used, effects) = with(|s| {
        let before = std::mem::replace(&mut s.wish, Wish::Show);
        let gone = unsafe { IsIconic(s.hwnd()).as_bool() || !IsWindowVisible(s.hwnd()).as_bool() };
        (s.used, s.effects.clone().filter(|_| s.options.genie && (gone || before != Wish::Show)))
    });
    match effects {
        Some(e) => e.restore(None, Settle::new(Wish::Show).finish()),
        None if used => settle(Wish::Show, false, Duration::ZERO),
        None => return false,
    }
    true
}

/// Raeumt nach einem Effekt auf: wenn er fertig ist, wenn sein Auftrag verloren geht, spaetestens nach `LIMIT`.
struct Settle {
    wish: Wish,
    finished: Arc<AtomicBool>,
}

impl Settle {
    fn new(wish: Wish) -> Self {
        let finished = Arc::new(AtomicBool::new(false));
        let f = finished.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(LIMIT).await;
            if !f.swap(true, SeqCst) {
                logbook::error("Effekte", "Ein Effekt hängt, das Fenster kommt ohne ihn aus");
                // Der naechste Effekt bekommt einen neuen Thread
                with(|s| s.effects = None);
                settle(wish, false, Duration::ZERO);
            }
        });
        Settle { wish, finished }
    }

    fn finish(self) -> impl FnOnce() + Send + 'static {
        move || {
            drop(self);
            note();
        }
    }
}

impl Drop for Settle {
    fn drop(&mut self) {
        let late = self.finished.swap(true, SeqCst);
        settle(self.wish, late, HANDOVER);
    }
}

/// Bringt das Fenster im Haupt-Thread in den zuletzt gewuenschten Zustand und wartet hoechstens `wait` darauf.
fn settle(done: Wish, late: bool, wait: Duration) {
    let Some(app) = app() else { return };
    let (tx, rx) = mpsc::channel();
    let handle = app.clone();
    let sent = app.run_on_main_thread(move || {
        if let Some(w) = handle.get_webview_window("main")
            && let Ok(h) = w.hwnd()
        {
            let visible = unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() };
            match after(done, with(|s| s.wish), late, visible) {
                Some(Wish::Show) => reveal(&w, h),
                Some(_) => conceal(&w, h),
                None => {}
            }
        }
        let _ = tx.send(());
    });
    if sent.is_ok() && !wait.is_zero() {
        let _ = rx.recv_timeout(wait);
    }
}

fn reveal(w: &tauri::WebviewWindow, h: HWND) {
    let _ = w.unminimize();
    let _ = w.show();
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        if !IsWindowVisible(h).as_bool() {
            let _ = ShowWindow(h, SW_SHOW);
        }
    }
    // Tests nehmen niemandem den Fokus
    if !cfg!(test) {
        let _ = w.set_focus();
    }
}

fn conceal(w: &tauri::WebviewWindow, h: HWND) {
    let _ = w.hide();
    unsafe {
        if IsWindowVisible(h).as_bool() {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

/// Klick auf das Symbol in der Taskleiste mitbekommen, nur solange der Flaschengeist an ist. Haupt-Thread.
fn hook(on: bool) {
    let h = with(|s| s.window);
    if h == 0 {
        return;
    }
    let h = HWND(h as _);
    unsafe {
        if !on {
            let _ = RemoveWindowSubclass(h, Some(messages), HOOK);
        } else if !SetWindowSubclass(h, Some(messages), HOOK, 0).as_bool() {
            logbook::error("Effekte", "Klicks auf die Taskleiste kommen nicht an");
        }
    }
}

unsafe extern "system" fn messages(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    let taken = match m {
        // Die unteren vier Bits gehoeren Windows
        WM_SYSCOMMAND => match (wp.0 & 0xfff0) as u32 {
            SC_MINIMIZE => minimize(),
            SC_RESTORE => unsafe { IsIconic(h) }.as_bool() && show(),
            _ => false,
        },
        WM_NCDESTROY => {
            let _ = unsafe { RemoveWindowSubclass(h, Some(messages), HOOK) };
            false
        }
        _ => false,
    };
    if taken { LRESULT(0) } else { unsafe { DefSubclassProc(h, m, wp, lp) } }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
