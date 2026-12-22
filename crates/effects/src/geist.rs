//! Flaschengeist: Das Fenster fliesst durch einen gebogenen Trichter in die Taskleiste. Reine Rechnung.
use crate::physik::{Rechteck, V, v};

fn misch(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}
/// Weiche Rampe, vorne und hinten ohne Knick
fn glatt(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}
fn sanft(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Stelle eines Fensterpunkts (Anteile `s`, `t`, wegen des Schattens auch etwas ausserhalb 0..1)
/// zum Fortschritt `f` (0 = Fenster, 1 = in der Taskleiste).
pub fn punkt(von: Rechteck, nach: Rechteck, f: f64, s: f64, t: f64) -> V {
    if nach.y + nach.h / 2.0 < von.y + von.h / 2.0 {
        // Taskleiste oben: gespiegelt rechnen
        let m = |r: Rechteck| Rechteck { y: -r.y - r.h, ..r };
        let p = punkt(m(von), m(nach), f, s, 1.0 - t);
        return v(p.x, -p.y);
    }
    // Erst laeuft die Unterkante vor und die Seiten biegen sich, dann rutscht der Rest nach.
    let unten = misch(von.y + von.h, nach.y + nach.h, sanft(f / 0.55));
    let oben = misch(von.y, nach.y, sanft((f - 0.18) / 0.82).powf(1.25));
    let y = misch(oben, unten, t);
    let q = (y - von.y) / (nach.y - von.y).max(1.0);
    let enge = sanft(f / 0.42) * glatt(q);
    let links = misch(von.x, nach.x, enge);
    let rechts = misch(von.x + von.b, nach.x + nach.b, enge);
    v(misch(links, rechts, s), y)
}

/// Deckkraft: Erst ganz am Ende loest sich der Rest auf.
pub fn deckkraft(f: f64) -> f64 {
    1.0 - sanft((f - 0.88) / 0.12)
}

#[cfg(test)]
mod tests {
    use super::*;
    const VON: Rechteck = Rechteck { x: 500.0, y: 200.0, b: 1280.0, h: 800.0 };
    const NACH: Rechteck = Rechteck { x: 1260.0, y: 1396.0, b: 40.0, h: 40.0 };

    #[test]
    fn beginnt_genau_am_fenster_und_endet_genau_am_symbol() {
        for (s, t) in [(0.0, 0.0), (1.0, 0.0), (0.4, 0.6), (1.0, 1.0)] {
            assert!((punkt(VON, NACH, 0.0, s, t) - v(500.0 + s * 1280.0, 200.0 + t * 800.0)).laenge() < 1e-9);
            let p = punkt(VON, NACH, 1.0, s, t);
            assert!(p.x >= 1259.9 && p.x <= 1300.1 && p.y >= 1395.9 && p.y <= 1436.1, "{p:?}");
        }
    }

    #[test]
    fn nichts_klappt_um_und_die_oberkante_laeuft_nur_abwaerts() {
        let mut zuletzt = f64::MIN;
        for i in 0..=100 {
            let f = i as f64 / 100.0;
            let o = punkt(VON, NACH, f, 0.0, 0.0);
            assert!(o.y >= zuletzt - 1e-9);
            zuletzt = o.y;
            for j in 0..20 {
                let t = j as f64 / 20.0;
                assert!(punkt(VON, NACH, f, 0.5, t + 0.05).y >= punkt(VON, NACH, f, 0.5, t).y);
                assert!(punkt(VON, NACH, f, 1.0, t).x > punkt(VON, NACH, f, 0.0, t).x);
            }
        }
    }

    #[test]
    fn mitten_drin_ist_es_oben_breit_und_unten_eng() {
        let breite = |t| punkt(VON, NACH, 0.45, 1.0, t).x - punkt(VON, NACH, 0.45, 0.0, t).x;
        assert!(breite(0.0) > 1000.0, "{}", breite(0.0));
        assert!(breite(1.0) < 200.0, "{}", breite(1.0));
    }

    #[test]
    fn taskleiste_oben_geht_auch() {
        let oben = Rechteck { x: 1260.0, y: 4.0, b: 40.0, h: 40.0 };
        assert!((punkt(VON, oben, 0.0, 0.2, 0.3) - v(756.0, 440.0)).laenge() < 1e-9);
        let p = punkt(VON, oben, 1.0, 0.5, 0.5);
        assert!(p.y > 3.0 && p.y < 45.0);
    }
}
