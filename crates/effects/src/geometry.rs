//! Punkte und Rechtecke in echten Bildschirmpixeln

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
    pub fn length(self) -> f64 {
        self.x.hypot(self.y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    /// Stelle zu Anteilen der Breite und Höhe
    pub fn at(self, s: f64, t: f64) -> V {
        v(self.x + self.w * s, self.y + self.h * t)
    }
    /// Anteile zu einer Stelle, höchstens bis zum Rand
    pub fn share(self, p: V) -> (f64, f64) {
        (((p.x - self.x) / self.w.max(1.0)).clamp(0.0, 1.0), ((p.y - self.y) / self.h.max(1.0)).clamp(0.0, 1.0))
    }
    /// Gleiche Größe auf anderem Bildschirm oder nach dem Losziehen: Der Punkt unter dem Zeiger bleibt unter dem Zeiger.
    pub fn resized(self, pointer: V, w: f64, h: f64) -> Rect {
        let (s, t) = self.share(pointer);
        Rect { x: pointer.x - s * w, y: pointer.y - t * h, w, h }
    }
    pub fn mix(self, o: Rect, t: f64) -> Rect {
        Rect { x: mix(self.x, o.x, t), y: mix(self.y, o.y, t), w: mix(self.w, o.w, t), h: mix(self.h, o.h, t) }
    }
    pub fn round(self) -> Rect {
        Rect { x: self.x.round(), y: self.y.round(), w: self.w.round(), h: self.h.round() }
    }
    pub fn contains(self, p: V) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.x + self.w && p.y < self.y + self.h
    }
}

pub fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Weiche Rampe von 0 nach 1
pub fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beim_umrechnen_der_groesse_bleibt_der_punkt_unter_dem_zeiger() {
        let r = Rect { x: 100.0, y: 50.0, w: 1000.0, h: 600.0 };
        let p = v(350.0, 65.0);
        // auf einen Bildschirm mit 150 %
        let n = r.resized(p, 1500.0, 900.0);
        assert_eq!((n.w, n.h), (1500.0, 900.0));
        assert_eq!(n.share(p), r.share(p));
        // Maximiert losgezogen: kleiner, und der Zeiger ist immer noch drin
        assert!(r.resized(v(1099.0, 51.0), 400.0, 300.0).contains(v(1099.0, 51.0)));
    }
}
