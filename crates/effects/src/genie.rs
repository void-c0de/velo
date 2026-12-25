//! Flaschengeist: Das Fenster fließt durch einen gebogenen Trichter in die Taskleiste und wieder heraus.
use crate::{effect::{Clock, Effect, Look}, geometry::*};

const IN: f64 = 0.6;
const OUT: f64 = 0.5;

pub struct Genie {
    window: Rect,
    target: Rect,
    image: (f64, f64),
    clock: Clock,
    back: bool,
}

impl Genie {
    pub fn into(window: Rect, target: Rect, image: (f64, f64)) -> Self {
        Genie { window, target, image, clock: Clock::new(IN), back: false }
    }
    pub fn out(window: Rect, target: Rect, image: (f64, f64)) -> Self {
        Genie { window, target, image, clock: Clock::new(OUT), back: true }
    }
    /// 0 = Fenster, 1 = in der Taskleiste
    fn progress(&self) -> f64 {
        if self.back { 1.0 - self.clock.progress } else { self.clock.progress }
    }
}

impl Effect for Genie {
    fn step(&mut self, dt: f64) -> bool {
        self.clock.step(dt)
    }
    fn place(&self, at: V) -> (V, f64) {
        (point(self.window, self.target, self.progress(), at.x / self.image.0.max(1.0), at.y / self.image.1.max(1.0)), 0.0)
    }
    fn look(&self) -> Look {
        // Erst ganz am Ende löst sich der Rest auf
        Look { opacity: 1.0 - smooth((self.progress() - 0.88) / 0.12), shadow: 1.0, progress: self.progress() }
    }
}

/// Vorne und hinten ohne Knick
fn bell(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Stelle eines Fensterpunkts (Anteile, wegen des Schattens auch etwas außerhalb 0..1) zum Fortschritt `f`
fn point(from: Rect, to: Rect, f: f64, s: f64, t: f64) -> V {
    if to.y + to.h / 2.0 < from.y + from.h / 2.0 {
        // Taskleiste oben: gespiegelt rechnen
        let m = |r: Rect| Rect { y: -r.y - r.h, ..r };
        let p = point(m(from), m(to), f, s, 1.0 - t);
        return v(p.x, -p.y);
    }
    // Erst läuft die Unterkante vor und die Seiten biegen sich, dann rutscht der Rest nach.
    let bottom = mix(from.y + from.h, to.y + to.h, smooth(f / 0.55));
    let top = mix(from.y, to.y, smooth((f - 0.18) / 0.82).powf(1.25));
    let y = mix(top, bottom, t);
    let q = (y - from.y) / (to.y - from.y).max(1.0);
    let narrow = smooth(f / 0.42) * bell(q);
    let left = mix(from.x, to.x, narrow);
    let right = mix(from.x + from.w, to.x + to.w, narrow);
    v(mix(left, right, s), y)
}

#[cfg(test)]
mod tests {
    use super::*;
    const FROM: Rect = Rect { x: 500.0, y: 200.0, w: 1280.0, h: 800.0 };
    const TO: Rect = Rect { x: 1260.0, y: 1396.0, w: 40.0, h: 40.0 };

    #[test]
    fn beginnt_genau_am_fenster_und_endet_genau_am_symbol() {
        for (s, t) in [(0.0, 0.0), (1.0, 0.0), (0.4, 0.6), (1.0, 1.0)] {
            assert!((point(FROM, TO, 0.0, s, t) - FROM.at(s, t)).length() < 1e-9);
            let p = point(FROM, TO, 1.0, s, t);
            assert!(p.x >= 1259.9 && p.x <= 1300.1 && p.y >= 1395.9 && p.y <= 1436.1, "{p:?}");
        }
    }

    #[test]
    fn nichts_klappt_um_und_die_oberkante_laeuft_nur_abwaerts() {
        let mut last = f64::MIN;
        for i in 0..=100 {
            let f = i as f64 / 100.0;
            let o = point(FROM, TO, f, 0.0, 0.0);
            assert!(o.y >= last - 1e-9);
            last = o.y;
            for j in 0..20 {
                let t = j as f64 / 20.0;
                assert!(point(FROM, TO, f, 0.5, t + 0.05).y >= point(FROM, TO, f, 0.5, t).y);
                assert!(point(FROM, TO, f, 1.0, t).x > point(FROM, TO, f, 0.0, t).x);
            }
        }
    }

    #[test]
    fn mitten_drin_ist_es_oben_breit_und_unten_eng() {
        let wide = |t| point(FROM, TO, 0.45, 1.0, t).x - point(FROM, TO, 0.45, 0.0, t).x;
        assert!(wide(0.0) > 1000.0, "{}", wide(0.0));
        assert!(wide(1.0) < 200.0, "{}", wide(1.0));
    }

    #[test]
    fn taskleiste_oben_geht_auch() {
        let above = Rect { x: 1260.0, y: 4.0, w: 40.0, h: 40.0 };
        assert!((point(FROM, above, 0.0, 0.2, 0.3) - v(756.0, 440.0)).length() < 1e-9);
        let p = point(FROM, above, 1.0, 0.5, 0.5);
        assert!(p.y > 3.0 && p.y < 45.0);
    }

    #[test]
    fn der_rueckweg_endet_genau_am_fenster_und_voll_deckend() {
        let mut g = Genie::out(FROM, TO, (1280.0, 800.0));
        assert!(g.look().opacity < 1e-9);
        let mut time = 0.0;
        while g.step(1.0 / 240.0) {
            time += 1.0 / 240.0;
        }
        assert!((0.45..0.55).contains(&time));
        assert_eq!(g.look().opacity, 1.0);
        assert!((g.place(v(1280.0, 800.0)).0 - v(1780.0, 1000.0)).length() < 1e-9);
    }
}
