//! Wackeln: 4×4 Massen an Federn verbiegen das Fenster als bikubische Bézier-Fläche. Jede Masse rechnet nur ihre
//! Auslenkung vom Sollplatz. Der gegriffene Punkt sitzt genau unter dem Zeiger, weiter weg wird die Feder weicher.
use crate::{effect::Effect, geometry::*};

/// Feder zum Sollplatz (1/s²), weit weg vom Griff und zusätzlich direkt daneben
pub const FAR: f64 = 270.0;
pub const NEAR: f64 = 1700.0;
/// Dämpfung, 1 wäre ganz ohne Überschwingen
pub const ZETA: f64 = 0.5;
/// Kopplung an die Nachbarn: Feder und Reibung
pub const LINK: f64 = 95.0;
const RUB: f64 = 3.0;
/// Weiter als so viele Pixel biegt sich nie etwas
pub const MAX_BEND: f64 = 150.0;
/// So lange nach dem Loslassen darf es höchstens schwingen
pub const LIMIT: f64 = 0.68;
/// Ab hier wird zusätzlich gebremst, damit am Ende nichts springt
const CALM: f64 = 0.5;
/// Andocken und Größenwechsel: Dauer und Anteil der Bewegung, der ins Schwingen geht
const GLIDE: f64 = 0.2;
const KICK: f64 = 0.25;
const STEP: f64 = 0.003;

#[derive(Clone, Copy, Default)]
struct Mass {
    /// Lage im Gitter, 0 bis 1
    s: f64,
    t: f64,
    off: V,
    speed: V,
    spring: f64,
}

#[derive(Clone, Copy)]
struct Glide {
    from: Rect,
    to: Rect,
    time: f64,
}

pub struct Wobble {
    masses: [Mass; 16],
    /// Sichtbare Lage der 16 Punkte
    shown: [V; 16],
    /// Größe des Fensterbilds
    image: (f64, f64),
    rest: Rect,
    grip: (f64, f64),
    /// 1 = Griff klebt am Zeiger, klingt nach dem Loslassen ab
    hold: f64,
    held: bool,
    pointer: V,
    glide: Option<Glide>,
    since: f64,
    hurry: bool,
    middle: f64,
}

fn bern(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t]
}
fn slope(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    [-3.0 * s * s, 3.0 * s * s - 6.0 * s * t, 6.0 * s * t - 3.0 * t * t, 3.0 * t * t]
}
fn blend(points: &[V; 16], a: [f64; 4], b: [f64; 4]) -> V {
    let mut sum = V::default();
    for (row, kb) in points.chunks_exact(4).zip(b) {
        for (p, ka) in row.iter().zip(a) {
            sum = sum + *p * (ka * kb);
        }
    }
    sum
}

impl Wobble {
    /// Fenster an der Stelle des Zeigers packen
    pub fn grab(rest: Rect, pointer: V) -> Self {
        let grip = rest.share(pointer);
        let masses = std::array::from_fn(|i| {
            let (s, t) = ((i % 4) as f64 / 3.0, (i / 4) as f64 / 3.0);
            let d = (s - grip.0).hypot((t - grip.1) * 0.8);
            Mass { s, t, spring: FAR + NEAR * (-d * d * 8.0).exp(), ..Mass::default() }
        });
        let mut w = Wobble { masses, shown: [V::default(); 16], image: (rest.w, rest.h), rest, grip, hold: 1.0, held: true, pointer, glide: None, since: 0.0, hurry: false, middle: 1.0 };
        w.show();
        w
    }

    pub fn rest(&self) -> Rect {
        self.rest
    }
    /// Sollplatz am Ende eines laufenden Größenwechsels
    pub fn goal(&self) -> Rect {
        let size = self.glide.map_or(self.rest, |g| g.to);
        if self.held { self.rest.resized(self.rest.at(self.grip.0, self.grip.1), size.w, size.h) } else { size }
    }

    /// Hierhin wandert der Griff beim nächsten `step`
    pub fn follow(&mut self, pointer: V) {
        self.pointer = pointer;
    }

    /// Beim Ziehen eine andere Größe annehmen (aus dem maximierten Zustand)
    pub fn resize(&mut self, w: f64, h: f64) {
        self.glide = Some(Glide { from: self.rest, to: Rect { w, h, ..self.rest }, time: 0.0 });
    }

    /// Loslassen: Alles schwingt ins Zielrechteck, das auch anders groß sein darf (Andocken).
    pub fn release(&mut self, target: Rect) {
        self.held = false;
        for m in &mut self.masses {
            m.spring = (FAR * 1.3).max(m.spring * 0.3);
        }
        self.aim(target);
    }

    /// Neues Ziel nach dem Loslassen, etwa weil das Fenster eine Mindestgröße hat
    pub fn aim(&mut self, target: Rect) {
        self.glide = (target != self.rest).then_some(Glide { from: self.rest, to: target, time: 0.0 });
        if self.glide.is_some() {
            // Kommt das neue Ziel spät, bleibt trotzdem Zeit zum Hingleiten
            self.since = self.since.min(LIMIT - GLIDE - 0.05);
        }
    }

    /// Klick ins schwingende Fenster: sofort zur Ruhe kommen
    pub fn hurry(&mut self) {
        self.hurry = true;
    }

    /// Größte Auslenkung in Pixeln, wie sie zu sehen ist
    pub fn bend(&self) -> f64 {
        self.masses.iter().zip(&self.shown).map(|(m, p)| (*p - self.rest.at(m.s, m.t)).length()).fold(0.0, f64::max)
    }

    /// Der Sollplatz wandert, die Massen bleiben mit dem Anteil `share` zurück.
    fn move_rest(&mut self, to: Rect, share: f64) {
        let from = self.rest;
        for m in &mut self.masses {
            m.off = m.off - (to.at(m.s, m.t) - from.at(m.s, m.t)) * share;
        }
        self.rest = to;
    }

    fn glide(&mut self, h: f64) {
        let Some(mut g) = self.glide else { return };
        g.time += if self.hurry { h * 6.0 } else { h };
        let left = 1.0 - (g.time / GLIDE).min(1.0);
        let r = g.from.mix(g.to, 1.0 - left * left * left);
        // Solange der Zeiger führt, ändert sich nur die Größe
        let at = self.rest.at(self.grip.0, self.grip.1);
        let r = if self.held { Rect { x: at.x - self.grip.0 * r.w, y: at.y - self.grip.1 * r.h, ..r } } else { r };
        self.glide = (left > 0.0).then_some(g);
        self.move_rest(if left > 0.0 || self.held { r } else { g.to }, KICK);
    }

    fn physics(&mut self, h: f64) {
        let old = self.masses;
        for (i, m) in self.masses.iter_mut().enumerate() {
            let mut a = m.off * -m.spring - m.speed * (2.0 * ZETA * m.spring.sqrt());
            let left = (i % 4 > 0).then(|| i - 1);
            let right = (i % 4 < 3).then_some(i + 1);
            for n in [left, right, i.checked_sub(4), Some(i + 4)].into_iter().flatten().filter_map(|n| old.get(n)) {
                a = a + (n.off - m.off) * LINK + (n.speed - m.speed) * RUB;
            }
            m.speed = m.speed + a * h;
            m.off = m.off + m.speed * h;
        }
    }

    fn quiet(&self) -> bool {
        self.masses.iter().all(|m| [m.off.x, m.off.y, m.speed.x / 14.0, m.speed.y / 14.0].iter().all(|e| e.abs() < 0.35))
    }

    fn show(&mut self) {
        let bent = self.masses.map(|m| {
            let l = m.off.length();
            if l < 1e-9 { V::default() } else { m.off * (MAX_BEND * (l / MAX_BEND).tanh() / l) }
        });
        // Am Griff genau null, damit er am Zeiger klebt
        let fix = blend(&bent, bern(self.grip.0), bern(self.grip.1)) * self.hold;
        for ((p, m), b) in self.shown.iter_mut().zip(&self.masses).zip(bent) {
            *p = self.rest.at(m.s, m.t) + b - fix;
        }
        self.middle = self.stretch(0.5, 0.5);
    }

    fn point(&self, s: f64, t: f64) -> V {
        blend(&self.shown, bern(s), bern(t))
    }

    /// Flächenverhältnis zur Ruhe: 1 = unverzerrt, darüber gedehnt
    fn stretch(&self, s: f64, t: f64) -> f64 {
        let a = blend(&self.shown, slope(s), bern(t)) * (1.0 / self.rest.w.max(1.0));
        let b = blend(&self.shown, bern(s), slope(t)) * (1.0 / self.rest.h.max(1.0));
        a.x * b.y - a.y * b.x
    }
}

impl Effect for Wobble {
    fn step(&mut self, dt: f64) -> bool {
        // Hängende Bilder dürfen nichts sprengen
        let dt = dt.clamp(0.0, 0.05);
        let n = (dt / STEP).ceil().max(1.0);
        let h = dt / n;
        let from = self.rest.at(self.grip.0, self.grip.1);
        for i in 1..=n as usize {
            if self.held {
                // Der Zeiger wandert innerhalb des Bildes gleichmäßig
                let p = from + (self.pointer - from) * (i as f64 / n);
                self.move_rest(Rect { x: p.x - self.grip.0 * self.rest.w, y: p.y - self.grip.1 * self.rest.h, ..self.rest }, 1.0);
            }
            self.glide(h);
            self.physics(h);
        }
        let mut done = false;
        if !self.held {
            self.since += dt;
            self.hold *= (-dt * 14.0).exp();
            let brake = if self.hurry { 120.0 } else if self.since > CALM { 25.0 } else { 0.0 };
            let keep = (-dt * brake).exp();
            for m in &mut self.masses {
                m.off = m.off * keep;
                m.speed = m.speed * keep;
            }
            done = self.since >= LIMIT || (self.glide.is_none() && self.quiet());
            if done {
                if let Some(g) = self.glide.take() {
                    self.rest = g.to;
                }
                for m in &mut self.masses {
                    (m.off, m.speed) = Default::default();
                }
            }
        }
        self.show();
        !done
    }

    fn place(&self, at: V) -> (V, f64) {
        let (w, h) = self.image;
        let inside = v(at.x.clamp(0.0, w), at.y.clamp(0.0, h));
        let (s, t) = (inside.x / w.max(1.0), inside.y / h.max(1.0));
        let glow = ((self.stretch(s, t) - self.middle) * 0.35).clamp(-0.09, 0.09);
        (self.point(s, t) + at - inside, glow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const R: Rect = Rect { x: 100.0, y: 100.0, w: 1280.0, h: 800.0 };
    const T: f64 = 1.0 / 240.0;

    fn grabbed() -> Wobble {
        Wobble::grab(R, v(600.0, 120.0))
    }
    /// zieht `far` Pixel nach rechts, wie eine schnelle Handbewegung
    fn pulled(far: f64) -> Wobble {
        let mut w = grabbed();
        for i in 1..=60 {
            w.follow(v(600.0 + far * smooth(i as f64 / 60.0), 120.0));
            w.step(T);
        }
        w
    }

    #[test]
    fn die_abgenommenen_werte_stehen_fest() {
        assert_eq!((FAR, NEAR, ZETA, LINK, MAX_BEND), (270.0, 1700.0, 0.5, 95.0, 150.0));
        let mut w = Wobble::grab(R, v(100.0, 100.0));
        // direkt am Griff fest, in der fernen Ecke weich
        assert!((w.masses[0].spring - 1970.0).abs() < 1e-9);
        assert!((w.masses[15].spring - 270.0).abs() < 0.1);
        let d2 = (1.0f64 / 3.0).powi(2);
        assert!((w.masses[1].spring - (270.0 + 1700.0 * (-d2 * 8.0).exp())).abs() < 1e-9);
        w.release(R);
        assert!((w.masses[0].spring - 591.0).abs() < 1e-9 && (w.masses[15].spring - 351.0).abs() < 1e-9);
    }

    #[test]
    fn ohne_bewegung_ist_die_flaeche_genau_das_fenster() {
        let mut w = grabbed();
        for _ in 0..480 {
            w.step(T);
        }
        for at in [v(0.0, 0.0), v(1280.0, 800.0), v(400.0, 333.0), v(-20.0, 830.0)] {
            let (p, glow) = w.place(at);
            assert!((p - at - v(100.0, 100.0)).length() < 1e-9 && glow.abs() < 1e-9);
        }
    }

    #[test]
    fn der_griff_klebt_genau_am_zeiger() {
        let mut w = grabbed();
        for i in 0..300 {
            let p = v(600.0 + 400.0 * (i as f64 * 0.05).sin(), 120.0 + i as f64 * 2.0);
            w.follow(p);
            w.step(T);
            assert!((w.place(v(500.0, 20.0)).0 - p).length() < 1e-6);
        }
    }

    #[test]
    fn die_ferne_seite_haengt_beim_ziehen_hinterher() {
        let mut w = grabbed();
        for i in 1..=40 {
            w.follow(v(600.0 + i as f64 * 6.0, 120.0));
            w.step(T);
        }
        let lag = |t: f64| w.point(0.4, t).x - w.rest().at(0.4, t).x;
        assert!(lag(1.0) < -25.0, "unten {}", lag(1.0));
        assert!(lag(0.0).abs() < lag(1.0).abs() / 2.0, "oben {}, unten {}", lag(0.0), lag(1.0));
    }

    #[test]
    fn nach_dem_loslassen_schwingt_es_ueber_und_steht_nach_0_4_s_fast_still() {
        for far in [200.0, 500.0] {
            let mut w = pulled(far);
            // mitten in der Bewegung loslassen
            for i in 1..=10 {
                w.follow(v(600.0 + far + i as f64 * 8.0, 120.0));
                w.step(T);
            }
            let target = w.rest();
            w.release(target);
            let (mut over, mut calm, mut time) = (0.0f64, 0.0, 0.0);
            while w.step(T) {
                time += T;
                over = over.max(w.point(0.5, 1.0).x - target.at(0.5, 1.0).x);
                if w.bend() > 2.0 {
                    calm = time;
                }
            }
            println!("{far}: über {over:.1} px, unter 2 px nach {calm:.3} s, Ende {time:.3} s");
            assert!(over > 3.0, "kein Überschwingen, also kein Wackeln");
            assert!((0.15..0.45).contains(&calm), "unter 2 px erst nach {calm}");
            assert!(time < 0.69, "Ende erst nach {time}");
            assert_eq!(w.rest(), target);
        }
    }

    #[test]
    fn es_biegt_sich_nie_weiter_als_erlaubt_und_haengende_bilder_sprengen_nichts() {
        let mut w = grabbed();
        for i in 0..2000 {
            w.follow(if i % 7 < 3 { v(0.0, 0.0) } else { v(2560.0, 1440.0) });
            w.step([0.0, T, 0.05, 3.0][i % 4]);
            // Punkt und Griff können in entgegengesetzte Richtungen am Anschlag sein
            assert!(w.bend() <= 2.0 * MAX_BEND, "{}", w.bend());
        }
        w.release(R);
        let mut n = 0;
        while w.step(T) {
            n += 1;
        }
        assert!(n < 170, "{n} Bilder");
        assert_eq!(w.place(v(1280.0, 800.0)).0, v(1380.0, 900.0));
    }

    #[test]
    fn andocken_gleitet_ohne_sprung_ins_neue_rechteck() {
        let mut w = pulled(300.0);
        let half = Rect { x: 0.0, y: 0.0, w: 1280.0, h: 1392.0 };
        let mut before = w.place(v(1280.0, 800.0)).0;
        w.release(half);
        loop {
            let more = w.step(T);
            let now = w.place(v(1280.0, 800.0)).0;
            assert!((now - before).length() < 60.0, "Sprung um {}", (now - before).length());
            before = now;
            if !more {
                break;
            }
        }
        assert!((before - v(1280.0, 1392.0)).length() < 1e-9);
    }

    #[test]
    fn aus_dem_maximierten_zustand_wird_es_unter_dem_zeiger_klein() {
        let full = Rect { x: 0.0, y: 0.0, w: 2560.0, h: 1392.0 };
        let mut w = Wobble::grab(full, v(1900.0, 14.0));
        w.resize(1280.0, 800.0);
        for i in 1..=120 {
            let p = v(1900.0 - i as f64 * 3.0, 14.0 + i as f64);
            w.follow(p);
            w.step(T);
            assert!((w.place(v(1900.0, 14.0)).0 - p).length() < 1e-6, "Griff verloren");
        }
        let r = w.rest();
        assert_eq!(w.goal(), r);
        assert!((r.w - 1280.0).abs() < 1e-9 && (r.h - 800.0).abs() < 1e-9 && r.contains(v(1540.0, 134.0)), "{r:?}");
    }

    #[test]
    fn ein_klick_beendet_das_schwingen_sofort() {
        let mut w = pulled(500.0);
        w.release(w.rest());
        w.hurry();
        let mut time = 0.0;
        while w.step(T) {
            time += T;
        }
        assert!(time < 0.07, "{time}");
    }

    #[test]
    fn bei_60_und_240_hz_gleiches_bild() {
        let run = |hz: usize| {
            let mut w = grabbed();
            for i in 1..=hz / 2 {
                w.follow(v(600.0 + 900.0 * i as f64 / hz as f64, 120.0));
                w.step(1.0 / hz as f64);
            }
            w.point(1.0, 1.0)
        };
        assert!((run(60) - run(240)).length() < 3.0);
    }
}
