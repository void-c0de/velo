//! Aus Gelee oder Flaschengeist werden Eckpunkte. Ein Rand rund ums Fenster traegt den Schatten.
use crate::{geist, physik::{Gelee, Rechteck, V, v}};

pub const SPALTEN: usize = 40;
pub const ZEILEN: usize = 56;
pub const PUNKTE: usize = (SPALTEN + 1) * (ZEILEN + 1);
/// Rand fuer den Schatten in Pixeln bei 100 %
pub const RAND: f64 = 64.0;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Ecke {
    /// Bildschirmpixel
    pub ort: [f32; 2],
    /// Pixel im Fensterbild, im Rand auch negativ
    pub lokal: [f32; 2],
    /// Aufhellung durch Verformung, in Ruhe 0
    pub glanz: f32,
}

pub fn indizes() -> Vec<u16> {
    let w = (SPALTEN + 1) as u16;
    let mut i = Vec::with_capacity(SPALTEN * ZEILEN * 6);
    for z in 0..ZEILEN as u16 {
        for s in 0..SPALTEN as u16 {
            let a = z * w + s;
            i.extend([a, a + 1, a + w, a + w, a + 1, a + w + 1]);
        }
    }
    i
}

/// Eine Reihe Raster im Rand, der Rest gleichmaessig im Fenster
fn stelle(i: usize, n: usize, laenge: f64, rand: f64) -> f64 {
    match i {
        0 => -rand,
        i if i == n => laenge + rand,
        i => laenge * (i - 1) as f64 / (n - 2) as f64,
    }
}

fn fuellen(aus: &mut Vec<Ecke>, b: f64, h: f64, rand: f64, f: impl Fn(f64, f64) -> (V, f64)) {
    aus.clear();
    for z in 0..=ZEILEN {
        let y = stelle(z, ZEILEN, h, rand);
        for s in 0..=SPALTEN {
            let x = stelle(s, SPALTEN, b, rand);
            let (p, glanz) = f(x, y);
            aus.push(Ecke { ort: [p.x as f32, p.y as f32], lokal: [x as f32, y as f32], glanz: glanz as f32 });
        }
    }
}

/// `b`, `h`: Groesse des Fensterbilds
pub fn gelee(aus: &mut Vec<Ecke>, g: &Gelee, b: f64, h: f64, rand: f64) {
    fuellen(aus, b, h, rand, |x, y| {
        let (ix, iy) = (x.clamp(0.0, b), y.clamp(0.0, h));
        let (s, t) = (ix / b, iy / h);
        let glanz = ((g.dehnung(s, t) - g.dehnung(0.5, 0.5)) * 0.35).clamp(-0.09, 0.09);
        (g.punkt(s, t) + v(x - ix, y - iy), glanz)
    });
}

pub fn geist(aus: &mut Vec<Ecke>, von: Rechteck, nach: Rechteck, f: f64, b: f64, h: f64, rand: f64) {
    fuellen(aus, b, h, rand, |x, y| (geist::punkt(von, nach, f, x / b, y / h), 0.0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physik::Werte;

    #[test]
    fn in_ruhe_liegt_jeder_punkt_pixelgenau() {
        let r = Rechteck { x: 300.0, y: 200.0, b: 1001.0, h: 641.0 };
        let mut e = Vec::new();
        gelee(&mut e, &Gelee::neu(r, Werte::default()), r.b, r.h, RAND);
        assert_eq!(e.len(), PUNKTE);
        for e in &e {
            assert!((e.ort[0] - 300.0 - e.lokal[0]).abs() < 1e-3 && (e.ort[1] - 200.0 - e.lokal[1]).abs() < 1e-3);
            assert!(e.glanz.abs() < 1e-6);
        }
        geist(&mut e, r, Rechteck { x: 1000.0, y: 1400.0, b: 40.0, h: 30.0 }, 0.0, r.b, r.h, RAND);
        for e in &e {
            assert!((e.ort[0] - 300.0 - e.lokal[0]).abs() < 1e-3 && (e.ort[1] - 200.0 - e.lokal[1]).abs() < 1e-3);
        }
        assert!(indizes().iter().all(|i| (*i as usize) < PUNKTE));
    }
}
