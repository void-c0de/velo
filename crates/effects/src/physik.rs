//! Gelee aus 4x4 Kontrollpunkten einer bikubischen Bezier-Flaeche. Reine Rechnung, kein Windows.

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct V {
    pub x: f64,
    pub y: f64,
}
pub fn v(x: f64, y: f64) -> V {
    V { x, y }
}
impl std::ops::Add for V {
    type Output = V;
    fn add(self, o: V) -> V {
        v(self.x + o.x, self.y + o.y)
    }
}
impl std::ops::Sub for V {
    type Output = V;
    fn sub(self, o: V) -> V {
        v(self.x - o.x, self.y - o.y)
    }
}
impl std::ops::Mul<f64> for V {
    type Output = V;
    fn mul(self, k: f64) -> V {
        v(self.x * k, self.y * k)
    }
}
impl V {
    pub fn laenge(self) -> f64 {
        self.x.hypot(self.y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rechteck {
    pub x: f64,
    pub y: f64,
    pub b: f64,
    pub h: f64,
}

/// Stellschrauben. Einheiten: 1/s² fuer Federn, 1/s fuer Reibung.
#[derive(Clone, Copy, Debug)]
pub struct Werte {
    /// Feder zum Ziel direkt am Griff und an der fernsten Ecke
    pub feder_nah: f64,
    pub feder_fern: f64,
    /// Feder zwischen Nachbarn
    pub nachbar: f64,
    /// Reibung beim Ziehen und beim Ausschwingen
    pub reibung: f64,
    pub reibung_frei: f64,
    /// Feder aller Punkte nach dem Loslassen
    pub feder_frei: f64,
    /// Ab dieser Auslenkung (Anteil der kurzen Seite) wird die Feder deutlich haerter
    pub weich: f64,
}
impl Default for Werte {
    fn default() -> Self {
        Werte {
            feder_nah: 420.0,
            feder_fern: 72.0,
            nachbar: 105.0,
            reibung: 5.5,
            reibung_frei: 8.0,
            feder_frei: 260.0,
            weich: 0.38,
        }
    }
}

/// Groesster Zeitschritt der Rechnung
pub const SCHRITT: f64 = 1.0 / 480.0;

/// Schneller als so viele Pixel je Sekunde wird kein Kontrollpunkt
const TEMPO: f64 = 9000.0;

fn bern(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t]
}
fn bern_abl(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    [-3.0 * s * s, 3.0 * s * s - 6.0 * s * t, 6.0 * s * t - 3.0 * t * t, 3.0 * t * t]
}

pub struct Gelee {
    p: [V; 16],
    v: [V; 16],
    ziel: Rechteck,
    griff: Option<(f64, f64)>,
    zeiger: V,
    feder: [f64; 16],
    pub werte: Werte,
}

fn ruhe(r: Rechteck, i: usize) -> V {
    v(r.x + r.b * (i % 4) as f64 / 3.0, r.y + r.h * (i / 4) as f64 / 3.0)
}

impl Gelee {
    pub fn neu(r: Rechteck, werte: Werte) -> Self {
        Gelee {
            p: std::array::from_fn(|i| ruhe(r, i)),
            v: [V::default(); 16],
            ziel: r,
            griff: None,
            zeiger: V::default(),
            feder: [werte.feder_frei; 16],
            werte,
        }
    }

    /// Fenster an der Stelle des Zeigers packen. Der Punkt der Flaeche unter dem Zeiger bleibt an ihm haengen.
    pub fn greifen(&mut self, zeiger: V) {
        let r = self.ziel;
        let g = (((zeiger.x - r.x) / r.b).clamp(0.0, 1.0), ((zeiger.y - r.y) / r.h).clamp(0.0, 1.0));
        self.griff = Some(g);
        self.zeiger = zeiger;
        // Abstand in Anteilen der Fensterbreite, damit Breite und Hoehe gleich zaehlen
        let seit = r.h / r.b;
        let ab = |i: usize| ((i % 4) as f64 / 3.0 - g.0).hypot(((i / 4) as f64 / 3.0 - g.1) * seit);
        let fern = (0..16).map(ab).fold(1e-9, f64::max);
        for i in 0..16 {
            let d = ab(i) / fern;
            self.feder[i] = self.werte.feder_nah + (self.werte.feder_fern - self.werte.feder_nah) * d.powf(0.7);
        }
    }

    /// Loslassen: Alles schwingt in das Zielrechteck, das auch eine andere Groesse haben darf (Andocken).
    pub fn loslassen(&mut self, ziel: Rechteck) {
        self.griff = None;
        self.ziel = ziel;
        self.feder = [self.werte.feder_frei; 16];
    }

    pub fn ziel(&self) -> Rechteck {
        self.ziel
    }

    /// `dt` Sekunden weiterrechnen, der Zeiger wandert dabei gleichmaessig zur neuen Stelle.
    pub fn weiter(&mut self, dt: f64, zeiger: V) {
        let dt = dt.clamp(0.0, 0.05);
        let n = (dt / SCHRITT).ceil().max(1.0);
        let von = self.zeiger;
        for i in 1..=n as usize {
            self.schritt(dt / n, von + (zeiger - von) * (i as f64 / n));
        }
    }

    fn schritt(&mut self, h: f64, zeiger: V) {
        if h <= 0.0 {
            return;
        }
        if let Some((gu, gv)) = self.griff {
            self.zeiger = zeiger;
            self.ziel.x = zeiger.x - gu * self.ziel.b;
            self.ziel.y = zeiger.y - gv * self.ziel.h;
        }
        let w = self.werte;
        let reibung = if self.griff.is_some() { w.reibung } else { w.reibung_frei };
        let grenze = w.weich * self.ziel.b.min(self.ziel.h);
        let u: [V; 16] = std::array::from_fn(|i| self.p[i] - ruhe(self.ziel, i));
        for i in 0..16 {
            let (s, z) = (i % 4, i / 4);
            let hart = 1.0 + (u[i].laenge() / grenze).powi(2);
            let mut a = u[i] * (-self.feder[i] * hart) - self.v[i] * reibung;
            let mut nachbar = |j: usize| a = a + (u[j] - u[i]) * w.nachbar;
            if s > 0 { nachbar(i - 1) }
            if s < 3 { nachbar(i + 1) }
            if z > 0 { nachbar(i - 4) }
            if z < 3 { nachbar(i + 4) }
            self.v[i] = self.v[i] + a * h;
        }
        for i in 0..16 {
            // Zeigerspruenge (Fernzugriff, haengende Bilder) duerfen das Fenster nicht wegschleudern
            let schnell = self.v[i].laenge() / TEMPO;
            if schnell > 1.0 {
                self.v[i] = self.v[i] * (1.0 / schnell);
            }
            self.p[i] = self.p[i] + self.v[i] * h;
            let (r, weit) = (ruhe(self.ziel, i), 2.2 * grenze);
            let u = self.p[i] - r;
            if u.laenge() > weit {
                self.p[i] = r + u * (weit / u.laenge());
            }
        }
        // Zwang: Die Flaeche geht am Griff genau durch den Zeiger. Verteilt nach Einfluss der Punkte.
        if let Some((gu, gv)) = self.griff {
            let (bu, bv) = (bern(gu), bern(gv));
            let g: [f64; 16] = std::array::from_fn(|i| bu[i % 4] * bv[i / 4]);
            let summe: f64 = g.iter().map(|x| x * x).sum();
            let fehlt = zeiger - self.punkt(gu, gv);
            for i in 0..16 {
                let d = fehlt * (g[i] / summe);
                self.p[i] = self.p[i] + d;
                self.v[i] = self.v[i] + d * (1.0 / h);
            }
        }
    }

    pub fn punkt(&self, s: f64, t: f64) -> V {
        self.mischen(bern(s), bern(t))
    }

    fn mischen(&self, a: [f64; 4], b: [f64; 4]) -> V {
        let mut r = V::default();
        for i in 0..16 {
            r = r + self.p[i] * (a[i % 4] * b[i / 4]);
        }
        r
    }

    /// Flaechenverhaeltnis zur Ruhe an einer Stelle: 1 = unverzerrt, >1 gedehnt
    pub fn dehnung(&self, s: f64, t: f64) -> f64 {
        let a = self.mischen(bern_abl(s), bern(t)) * (1.0 / self.ziel.b);
        let b = self.mischen(bern(s), bern_abl(t)) * (1.0 / self.ziel.h);
        a.x * b.y - a.y * b.x
    }

    /// Groesste Auslenkung in Pixeln
    pub fn auslenkung(&self) -> f64 {
        (0..16).map(|i| (self.p[i] - ruhe(self.ziel, i)).laenge()).fold(0.0, f64::max)
    }

    pub fn ruhig(&self) -> bool {
        self.auslenkung() < 0.35 && self.v.iter().all(|v| v.laenge() < 6.0)
    }

    /// Rest der Auslenkung herausnehmen (0 = nichts, 1 = alles), damit das Ende garantiert passt.
    pub fn beruhigen(&mut self, anteil: f64) {
        for i in 0..16 {
            let r = ruhe(self.ziel, i);
            self.p[i] = r + (self.p[i] - r) * (1.0 - anteil);
            self.v[i] = self.v[i] * (1.0 - anteil);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const R: Rechteck = Rechteck { x: 100.0, y: 100.0, b: 1280.0, h: 800.0 };
    const T: f64 = 1.0 / 240.0;

    fn gegriffen() -> Gelee {
        let mut g = Gelee::neu(R, Werte::default());
        g.greifen(v(600.0, 120.0));
        g
    }

    #[test]
    fn in_ruhe_ist_die_flaeche_genau_das_fenster() {
        let g = Gelee::neu(R, Werte::default());
        for (s, t) in [(0.0, 0.0), (1.0, 1.0), (0.3, 0.7), (0.5, 0.1)] {
            let p = g.punkt(s, t);
            assert!((p - v(100.0 + s * 1280.0, 100.0 + t * 800.0)).laenge() < 1e-9);
            assert!((g.dehnung(s, t) - 1.0).abs() < 1e-9);
        }
        assert!(g.ruhig());
    }

    #[test]
    fn ohne_bewegung_bleibt_alles_stehen() {
        let mut g = gegriffen();
        for _ in 0..480 {
            g.weiter(T, v(600.0, 120.0));
        }
        assert!(g.auslenkung() < 1e-6);
    }

    #[test]
    fn der_griff_klebt_am_zeiger() {
        let mut g = gegriffen();
        for i in 0..300 {
            let z = v(600.0 + 400.0 * (i as f64 * 0.05).sin(), 120.0 + i as f64 * 2.0);
            g.weiter(T, z);
            assert!((g.punkt(500.0 / 1280.0, 20.0 / 800.0) - z).laenge() < 1e-6);
        }
    }

    #[test]
    fn die_ferne_seite_haengt_beim_ziehen_hinterher() {
        let mut g = gegriffen();
        for i in 1..=40 {
            g.weiter(T, v(600.0 + i as f64 * 6.0, 120.0));
        }
        let unten = g.punkt(0.5, 1.0).x - (g.ziel().x + 640.0);
        let oben = g.punkt(0.5, 0.0).x - (g.ziel().x + 640.0);
        assert!(unten < -25.0, "unten {unten}");
        assert!(oben.abs() < unten.abs() / 2.0, "oben {oben}, unten {unten}");
    }

    #[test]
    fn nach_dem_loslassen_schwingt_es_ueber_und_kommt_zur_ruhe() {
        let mut g = gegriffen();
        for i in 1..=60 {
            g.weiter(T, v(600.0 + i as f64 * 6.0, 120.0));
        }
        let ziel = g.ziel();
        g.loslassen(ziel);
        let (mut drueber, mut zeit) = (false, 0.0);
        while !g.ruhig() {
            g.weiter(T, V::default());
            zeit += T;
            drueber |= g.punkt(0.5, 1.0).x > ziel.x + ziel.b / 2.0 + 3.0;
            assert!(zeit < 2.0, "schwingt nach {zeit} s noch {} px", g.auslenkung());
        }
        assert!(drueber, "kein Ueberschwingen, also kein Gelee");
        assert!(zeit > 0.3);
        assert_eq!(g.ziel(), ziel);
    }

    #[test]
    fn wildes_ruetteln_und_haengende_bilder_sprengen_nichts() {
        let mut g = gegriffen();
        for i in 0..2000 {
            let z = if i % 7 < 3 { v(0.0, 0.0) } else { v(2560.0, 1440.0) };
            g.weiter([0.0, T, 0.05, 3.0][i % 4], z);
            assert!(g.auslenkung().is_finite() && g.auslenkung() < 1000.0, "{}", g.auslenkung());
        }
        g.loslassen(R);
        for _ in 0..960 {
            g.weiter(T, V::default());
        }
        assert!(g.ruhig(), "{}", g.auslenkung());
    }

    #[test]
    fn andocken_verformt_ins_neue_rechteck() {
        let mut g = gegriffen();
        let halb = Rechteck { x: 0.0, y: 0.0, b: 1280.0, h: 1392.0 };
        g.loslassen(halb);
        for _ in 0..720 {
            g.weiter(T, V::default());
        }
        g.beruhigen(1.0);
        assert!((g.punkt(1.0, 1.0) - v(1280.0, 1392.0)).laenge() < 1e-9);
    }

    #[test]
    fn bei_60_und_240_hz_gleiches_bild() {
        let lauf = |hz: usize| {
            let mut g = gegriffen();
            for i in 1..=hz / 2 {
                let s = i as f64 / hz as f64;
                g.weiter(1.0 / hz as f64, v(600.0 + 900.0 * s, 120.0));
            }
            g.punkt(1.0, 1.0)
        };
        assert!((lauf(60) - lauf(240)).laenge() < 3.0);
    }
}
