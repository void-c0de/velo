//! Aus einem Effekt werden Eckpunkte. Ein Rand rund ums Fenster trägt den Schatten.
use crate::{effect::Effect, geometry::*};

pub const COLS: usize = 40;
pub const ROWS: usize = 56;
pub const POINTS: usize = (COLS + 1) * (ROWS + 1);
/// Rand für den Schatten in Pixeln bei 100 %
pub const MARGIN: f64 = 64.0;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Vertex {
    /// Bildschirmpixel
    pub pos: [f32; 2],
    /// Pixel im Fensterbild, im Rand auch negativ
    pub at: [f32; 2],
    /// Aufhellung durch Verformung, in Ruhe 0
    pub glow: f32,
}

pub fn indices() -> Vec<u16> {
    let w = (COLS + 1) as u16;
    let mut out = Vec::with_capacity(COLS * ROWS * 6);
    for row in 0..ROWS as u16 {
        for col in 0..COLS as u16 {
            let a = row * w + col;
            out.extend([a, a + 1, a + w, a + w, a + 1, a + w + 1]);
        }
    }
    out
}

/// Eine Reihe liegt im Rand, der Rest gleichmäßig im Fenster
fn spot(i: usize, n: usize, length: f64, margin: f64) -> f64 {
    match i {
        0 => -margin,
        i if i == n => length + margin,
        i => length * (i - 1) as f64 / (n - 2) as f64,
    }
}

/// `image`: Größe des Fensterbilds. Ergibt immer genau `POINTS` Ecken.
pub fn build(out: &mut Vec<Vertex>, image: (f64, f64), margin: f64, place: impl Fn(V) -> (V, f64)) {
    out.clear();
    for row in 0..=ROWS {
        let y = spot(row, ROWS, image.1, margin);
        for col in 0..=COLS {
            let x = spot(col, COLS, image.0, margin);
            let (p, glow) = place(v(x, y));
            out.push(Vertex { pos: [p.x as f32, p.y as f32], at: [x as f32, y as f32], glow: glow as f32 });
        }
    }
}

pub fn of(out: &mut Vec<Vertex>, image: (f64, f64), margin: f64, effect: &dyn Effect) {
    build(out, image, margin, |at| effect.place(at));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{burn::Burn, genie::Genie, wobble::Wobble};

    /// Ohne diese Eigenschaft springt das Bild beim Wechsel zwischen echtem Fenster und Ebene.
    #[test]
    fn jeder_effekt_beginnt_pixelgenau_am_fenster() {
        let r = Rect { x: 300.0, y: 200.0, w: 1001.0, h: 641.0 };
        let size = (r.w, r.h);
        let effects: [Box<dyn Effect>; 3] = [Box::new(Wobble::grab(r, v(400.0, 210.0))), Box::new(Genie::into(r, Rect { x: 1000.0, y: 1400.0, w: 40.0, h: 30.0 }, size)), Box::new(Burn::new(r, size))];
        for e in &effects {
            let mut out = Vec::new();
            of(&mut out, size, MARGIN, e.as_ref());
            assert_eq!(out.len(), POINTS);
            for p in &out {
                assert!((p.pos[0] - 300.0 - p.at[0]).abs() < 1e-3 && (p.pos[1] - 200.0 - p.at[1]).abs() < 1e-3);
                assert!(p.glow.abs() < 1e-6);
            }
        }
        assert!(indices().iter().all(|i| (*i as usize) < POINTS));
    }
}
