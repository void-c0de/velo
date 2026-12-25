//! Abläufe rund um ein echtes Fenster: ziehen, minimieren, wiederherstellen, schließen
use crate::{
    burn::Burn, effect::Effect, genie::Genie, geometry::*, hand::{Hand, Report}, layer::{Cloak, Layer, Still}, load::Load, renderer::Image, service::Options,
    snap::{Preview, Snap, snap}, system::{self, now}, wobble::Wobble,
};
use std::{sync::{atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst}, mpsc}, time::{Duration, Instant}};
use windows::Win32::{Foundation::*, UI::{HiDpi::*, WindowsAndMessaging::*}};
use windows::core::Result;

/// Erst ab so viel Bewegung (bei 100 %) ist es ein Ziehen, sonst ein Klick
const THRESHOLD: f64 = 3.0;
/// Älter darf das Foto beim Losziehen nicht sein
const FRESH: f64 = 0.4;
/// So lange nach dem Loslassen wartet der Effekt höchstens auf eine hängende Oberfläche
const PATIENCE: f64 = 1.5;

#[derive(Debug, PartialEq)]
pub(crate) enum End {
    /// Nur ein Klick, zu sehen war nichts
    Click,
    Done,
    /// Der Effekt ist raus, Windows soll weitermachen
    Native,
}

/// Fenster, das Velo selbst angedockt hat, und seine Größe davor
#[derive(Clone, Copy)]
pub(crate) struct Docked {
    pub at: Rect,
    pub size: (f64, f64),
}

/// Bild des Fensters in der Taskleiste, für den Rückweg
pub(crate) struct Bottle {
    pub image: Image,
    pub target: Rect,
    pub since: Instant,
}

pub(crate) struct Play<'a> {
    pub h: HWND,
    pub layer: &'a mut Layer,
    pub hand: &'a mut dyn Hand,
    pub load: &'a mut Load,
    pub options: Options,
    /// So viele Aufträge warten schon
    pub waiting: &'a AtomicUsize,
    /// Die Effekte wurden gerade ausgeschaltet
    pub quit: &'a AtomicBool,
    pub report: Report,
}

/// Wohin das Fenster beim Loslassen kommt
#[derive(Clone, Copy)]
enum Goal {
    Place(Rect),
    /// Vorher hierhin, damit es auf dem richtigen Bildschirm maximiert und Windows den Platz zum Zurückkehren kennt
    Maximize(Rect),
}

/// Fenster in einem eigenen Thread setzen: Die Oberfläche darf dabei hängen, ohne dass Bilder ausfallen.
fn carry_out(h: HWND, goal: Goal) -> Result<mpsc::Receiver<Result<Rect>>> {
    let (tx, rx) = mpsc::channel();
    let raw = h.0 as isize;
    let run = move || {
        let h = HWND(raw as _);
        let _ = tx.send(unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            match goal {
                Goal::Place(r) => system::place(h, r),
                Goal::Maximize(r) => system::place(h, r).and_then(|_| {
                    let _ = ShowWindow(h, SW_SHOWMAXIMIZED);
                    system::frame(h)
                }),
            }
        });
    };
    std::thread::Builder::new().name("effekt-setzen".into()).spawn(run).map_err(|_| windows::core::Error::from(E_OUTOFMEMORY))?;
    Ok(rx)
}

impl Play<'_> {
    /// Foto samt Prüfung, ob die Grafikkarte dafür zu lange braucht
    fn photograph(&mut self) -> Result<Option<(Image, Rect)>> {
        let t = Instant::now();
        let p = self.layer.photograph(self.h)?;
        self.report.photographed = now();
        let pixels = p.1.w * p.1.h;
        Ok((!self.load.photo(t.elapsed(), pixels, Instant::now())).then_some(p))
    }

    /// Ein Bild zeigen. Zurück kommen seine Dauer in Sekunden und ob es zu oft stockt.
    fn frame(&mut self, e: &dyn Effect, image: &Image, preview: Option<&Preview>, since: &mut f64) -> Result<(f64, bool)> {
        self.layer.draw(e, image, 1.0, preview)?;
        self.layer.tick();
        let t = now();
        let dt = (t - *since).max(0.0);
        *since = t;
        self.report.frames.push(dt * 1000.0);
        Ok((dt, self.load.frame(Duration::from_secs_f64(dt), Instant::now())))
    }

    /// Effekt mit fester Dauer. Stockt es zu oft, springt er ans Ende.
    fn run(&mut self, e: &mut dyn Effect, image: &Image) -> Result<()> {
        let (mut dt, mut since) = (1.0 / 240.0, now());
        while e.step(dt) {
            let slow;
            (dt, slow) = self.frame(e, image, None, &mut since)?;
            if slow || self.quit.load(SeqCst) {
                dt = f64::MAX;
            }
        }
        self.frame(e, image, None, &mut since)?;
        Ok(())
    }

    fn shape(&mut self) {
        let zoomed = unsafe { IsZoomed(self.h).as_bool() };
        self.layer.shape(if zoomed { 0.0 } else { self.options.radius }, self.options.shadow && !zoomed);
    }

    /// Ebene ausblenden und den letzten Klick nachreichen
    fn reveal(&mut self, c: Cloak, e: &dyn Effect, image: &Image, mut click: Option<crate::layer::Click>) -> Result<()> {
        self.layer.uncover(c, e, image)?;
        self.report.revealed = now();
        click = self.layer.click().or(click);
        self.layer.let_through();
        if let Some(c) = click {
            self.hand.click(self.h, c);
        }
        let waiting = self.waiting;
        self.layer.fade(e, image, || waiting.load(SeqCst) > 0)?;
        self.report.done = now();
        Ok(())
    }

    pub fn drag(&mut self, docked: &mut Option<Docked>) -> Result<End> {
        let first = self.hand.pointer();
        if !first.down {
            return Ok(End::Click);
        }
        let Some((mut image, mut start)) = self.photograph()? else { return Ok(End::Native) };
        let far = THRESHOLD * system::scale(self.h);
        loop {
            let p = self.hand.pointer();
            if !p.down || p.cancel {
                return Ok(End::Click);
            }
            if (p.at - first.at).length() >= far {
                break;
            }
            self.layer.beat();
        }
        if now() - self.report.photographed > FRESH {
            match self.photograph()? {
                Some(p) => (image, start) = p,
                None => return Ok(End::Native),
            }
        }
        let zoomed = unsafe { IsZoomed(self.h).as_bool() };
        let free = system::free_size(self.h).or(docked.filter(|d| d.at == start).map(|d| d.size));
        // Reihenfolge zählt: Bei einem Fehler erscheint erst das echte Fenster, dann verschwindet die Ebene.
        let _still = Still::new(self.h);
        let _curtain = self.layer.curtain();
        self.shape();
        let mut w = Wobble::grab(start, first.at);
        let cloak = self.layer.cover(self.h, &w, &image)?;
        self.report.cloaked = now();
        self.layer.reshape(self.options.radius, true);
        if let Some((fw, fh)) = free {
            w.resize(fw, fh);
            if zoomed {
                unsafe {
                    let _ = ShowWindowAsync(self.h, SW_SHOWNOACTIVATE);
                }
            }
        }
        let end = match self.hold(&mut w, &image, first.at) {
            Ok(Some(p)) => p,
            // Stockt es oder ist die Ebene kaputt, steht das Fenster sofort dort, wo es gerade zu sehen war
            other => {
                let _ = system::place(self.h, w.goal());
                return other.map(|_| End::Native);
            }
        };
        self.report.released = now();
        self.settle(&mut w, &image, cloak, end, start, zoomed, docked)?;
        Ok(End::Done)
    }

    /// Solange die Taste gedrückt ist. `None`: Es stockt zu oft.
    fn hold(&mut self, w: &mut Wobble, image: &Image, first: V) -> Result<Option<crate::hand::Pointer>> {
        let (mut dt, mut since, mut preview) = (1.0 / 240.0, now(), Preview::default());
        // Bis die Ebene zu sehen war, ist der Zeiger weitergewandert. Das holt das Fenster weich auf statt mit einem Ruck.
        let (begin, mut lag) = (since, None);
        loop {
            system::check(self.h)?;
            let p = self.hand.pointer();
            let behind = *lag.get_or_insert(p.at - first);
            if !p.down || p.cancel {
                // Der Weg seit der letzten Abfrage gehört dazu
                w.follow(p.at);
                w.step(dt);
                return Ok(Some(p));
            }
            w.follow(p.at - behind * (1.0 - smooth((now() - begin) / 0.09)));
            w.step(dt);
            let target = system::screen(p.at).filter(|_| system::snapping()).and_then(|s| Some(match snap(p.at, &s)? {
                Snap::Maximize => s.work,
                Snap::Place(r) => r,
            }));
            preview.step(dt, p.at, target);
            let slow;
            (dt, slow) = self.frame(w, image, Some(&preview), &mut since)?;
            if slow || self.quit.load(SeqCst) {
                return Ok(None);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn settle(&mut self, w: &mut Wobble, image: &Image, cloak: Cloak, p: crate::hand::Pointer, start: Rect, zoomed: bool, docked: &mut Option<Docked>) -> Result<()> {
        let free = w.goal();
        let screen = system::screen(p.at);
        let snapped = screen.filter(|_| !p.cancel && system::snapping()).and_then(|s| snap(p.at, &s));
        let old = docked.take();
        let (goal, mut aim) = match (snapped, screen) {
            _ if p.cancel && zoomed => (Goal::Maximize(free), start),
            _ if p.cancel => {
                *docked = old.filter(|d| d.at == start);
                (Goal::Place(start), start)
            }
            (Some(Snap::Maximize), Some(s)) => {
                // Zurück geht es später an den alten Platz, wenn der auf demselben Bildschirm liegt
                let before = if !zoomed && old.is_none() && s.full.contains(start.at(0.5, 0.5)) { start } else { free };
                (Goal::Maximize(before), s.work)
            }
            (Some(Snap::Place(r)), _) => (Goal::Place(r), r),
            _ => {
                let r = system::for_screen(self.h, free.round(), p.at);
                let r = screen.map_or(r, |s| s.reachable(r));
                (Goal::Place(r), r)
            }
        };
        let full = matches!(goal, Goal::Maximize(_));
        // Das getarnte Fenster sofort an sein Ziel, dann hat die Oberfläche während des Ausschwingens Zeit
        let moved = carry_out(self.h, goal)?;
        self.layer.reshape(if full { 0.0 } else { self.options.radius }, self.options.shadow && !full);
        self.layer.catch(aim);
        w.release(aim);
        let (mut dt, mut since) = (1.0 / 240.0, now());
        let (mut there, mut again, mut click) = (false, 0, None);
        loop {
            system::check(self.h)?;
            if !there && let Ok(r) = moved.try_recv() {
                there = true;
                let r = r?;
                if let Some(Snap::Place(_)) = snapped {
                    *docked = Some(Docked { at: r, size: (free.w, free.h) });
                }
                if r != aim {
                    aim = r;
                    w.aim(aim);
                    self.layer.catch(aim);
                }
            }
            click = self.layer.click().or(click);
            if click.is_some() || self.waiting.load(SeqCst) > 0 {
                w.hurry();
            }
            let more = w.step(dt);
            let slow;
            (dt, slow) = self.frame(w, image, None, &mut since)?;
            if slow {
                w.hurry();
            }
            if more || !(there || now() - self.report.released > PATIENCE) {
                continue;
            }
            // Hat das Fenster seine Größe erst später geändert, gleitet das Bild noch dorthin
            let real = system::frame(self.h)?;
            if real == aim || again == 2 {
                break;
            }
            again += 1;
            aim = real;
            w.aim(aim);
            self.layer.catch(aim);
        }
        self.reveal(cloak, w, image, click)
    }

    /// In die Taskleiste fließen und dann wirklich minimieren
    pub fn minimize(&mut self, target: Rect) -> Result<Option<Bottle>> {
        let Some((image, window)) = self.photograph()? else { return Ok(None) };
        self.report.target = target;
        let _still = Still::new(self.h);
        let _curtain = self.layer.curtain();
        self.shape();
        let mut e = Genie::into(window, target, image.size());
        let cloak = self.layer.cover(self.h, &e, &image)?;
        self.report.cloaked = now();
        self.layer.reshape(self.options.radius, true);
        self.run(&mut e, &image)?;
        unsafe {
            // Minimieren, solange es getarnt ist: keine zweite Animation von Windows
            let _ = ShowWindow(self.h, SW_MINIMIZE);
        }
        drop(cloak);
        self.report.done = now();
        Ok(Some(Bottle { image, target, since: Instant::now() }))
    }

    /// Verbrennen und dann wirklich verstecken
    pub fn close(&mut self, target: Rect) -> Result<Option<Bottle>> {
        let Some((image, window)) = self.photograph()? else { return Ok(None) };
        let _curtain = self.layer.curtain();
        if self.options.burn {
            self.shape();
            let mut e = Burn::new(window, image.size());
            let cloak = self.layer.cover(self.h, &e, &image)?;
            self.report.cloaked = now();
            self.layer.reshape(self.options.radius, true);
            let r = self.run(&mut e, &image);
            unsafe {
                let _ = ShowWindow(self.h, SW_HIDE);
            }
            drop(cloak);
            r?;
        }
        self.report.done = now();
        Ok(Some(Bottle { image, target, since: Instant::now() }))
    }

    /// Aus der Taskleiste herausfließen
    pub fn restore(&mut self, b: &Bottle, target: Rect) -> Result<()> {
        let _still = Still::new(self.h);
        let _curtain = self.layer.curtain();
        let cloak = self.layer.hidden(self.h)?;
        self.report.cloaked = now();
        bring_back(self.h, self.hand.activate());
        let window = system::frame(self.h)?;
        self.shape();
        let mut e = Genie::out(window, target, b.image.size());
        self.layer.appear(&e, &b.image)?;
        self.run(&mut e, &b.image)?;
        self.reveal(cloak, &e, &b.image, None)
    }
}

/// Minimiertes oder verstecktes Fenster zeigen
pub(crate) fn bring_back(h: HWND, activate: bool) {
    unsafe {
        let _ = match (IsIconic(h).as_bool(), activate) {
            (true, true) => ShowWindow(h, SW_RESTORE),
            (true, false) => ShowWindow(h, SW_SHOWNOACTIVATE),
            (false, _) => ShowWindow(h, SW_SHOWNA),
        };
        if activate {
            let _ = SetForegroundWindow(h);
        }
    }
}
