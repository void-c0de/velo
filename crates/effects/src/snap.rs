//! Ersatz für Aero Snap: Wohin gehört das Fenster, wenn der Zeiger hier loslässt? Dazu die Vorschaufläche.
use crate::geometry::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Snap {
    Maximize,
    Place(Rect),
}

/// Bildschirm unter dem Zeiger
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub full: Rect,
    /// ohne Taskleiste
    pub work: Rect,
    /// [links, oben, rechts]: Dort grenzt kein weiterer Bildschirm an.
    pub edge: [bool; 3],
    pub scale: f64,
}

/// So viel vom oberen Fensterrand bleibt über der Taskleiste (bei 100 %)
const STRIP: f64 = 40.0;

impl Screen {
    /// Losgelassen wird nie so, dass die Titelleiste hinter der Taskleiste oder über dem oberen Rand liegt: Dort ließe
    /// sich das Fenster nicht mehr greifen.
    pub fn reachable(&self, r: Rect) -> Rect {
        let work = self.work;
        let y = r.y.min(work.y + (work.h - STRIP * self.scale).max(0.0));
        let [_, top, _] = self.edge;
        Rect { y: if top { y.max(work.y) } else { y }.round(), ..r }
    }
}

pub fn snap(p: V, s: &Screen) -> Option<Snap> {
    let near = 2.0 * s.scale;
    let corner = 80.0 * s.scale;
    let [left, top, right] = s.edge;
    let left = left && p.x < s.full.x + near;
    let right = right && p.x >= s.full.x + s.full.w - near;
    if !(left || right) {
        return (top && p.y < s.full.y + near).then_some(Snap::Maximize);
    }
    let work = s.work;
    let mut r = Rect { w: (work.w / 2.0).floor(), ..work };
    if right {
        r.x = work.x + work.w - r.w;
    }
    let half = (work.h / 2.0).floor();
    if p.y < work.y + corner {
        r.h = half;
    } else if p.y > work.y + work.h - corner {
        r.y = work.y + work.h - half;
        r.h = half;
    }
    Some(Snap::Place(r))
}

/// Fläche, die beim Ziehen an den Rand zeigt, wohin das Fenster kommt. Sie wächst vom Zeiger aus auf.
#[derive(Default)]
pub struct Preview {
    pub rect: Rect,
    from: Rect,
    to: Rect,
    grown: f64,
    /// 0 = unsichtbar
    pub opacity: f64,
}

impl Preview {
    pub fn step(&mut self, dt: f64, pointer: V, target: Option<Rect>) {
        if let Some(t) = target.map(|t| Rect { x: t.x + 8.0, y: t.y + 8.0, w: (t.w - 16.0).max(1.0), h: (t.h - 16.0).max(1.0) })
            && (t != self.to || self.opacity <= 0.0)
        {
            self.from = if self.opacity > 0.0 { self.rect } else { Rect { x: pointer.x, y: pointer.y, w: 1.0, h: 1.0 }.mix(t, 0.6) };
            (self.to, self.grown) = (t, 0.0);
        }
        self.grown = (self.grown + dt / 0.18).min(1.0);
        let left = 1.0 - self.grown;
        self.rect = self.from.mix(self.to, 1.0 - left * left * left);
        self.opacity = (self.opacity + dt / if target.is_some() { 0.12 } else { -0.12 }).clamp(0.0, 1.0);
    }
}

pub const SHADER: &str = "
float4 paint(P p) {
  float d = rounded(p.at - image * 0.5, image * 0.5, 10 * scale);
  float inside = saturate(0.5 - d);
  float line_ = inside * saturate(1.5 + d / scale);
  float light = 0.10 + 0.08 * (1 - p.at.y / image.y);
  float a = inside * 0.26 + line_ * 0.30;
  return float4(float3(0.62, 0.70, 0.86) * inside * light + line_ * 0.34, a);
}";

#[cfg(test)]
mod tests {
    use super::*;
    const S: Screen = Screen { full: Rect { x: 0.0, y: 0.0, w: 2560.0, h: 1440.0 }, work: Rect { x: 0.0, y: 0.0, w: 2560.0, h: 1392.0 }, edge: [true; 3], scale: 1.0 };

    #[test]
    fn mitte_oben_seiten_und_ecken() {
        assert_eq!(snap(v(900.0, 300.0), &S), None);
        assert_eq!(snap(v(900.0, 0.0), &S), Some(Snap::Maximize));
        assert_eq!(snap(v(0.0, 700.0), &S), Some(Snap::Place(Rect { x: 0.0, y: 0.0, w: 1280.0, h: 1392.0 })));
        assert_eq!(snap(v(2559.0, 1430.0), &S), Some(Snap::Place(Rect { x: 1280.0, y: 696.0, w: 1280.0, h: 696.0 })));
    }

    #[test]
    fn an_der_naht_zum_nachbarschirm_dockt_nichts_an() {
        assert_eq!(snap(v(2559.0, 700.0), &Screen { edge: [true, true, false], ..S }), None);
    }

    #[test]
    fn die_titelleiste_bleibt_beim_loslassen_erreichbar() {
        let at = |y| Rect { x: 300.0, y, w: 900.0, h: 560.0 };
        assert_eq!(S.reachable(at(1430.0)), at(1352.0), "hinter der Taskleiste");
        assert_eq!(S.reachable(at(-100.0)), at(0.0), "über dem Rand");
        assert_eq!(S.reachable(at(900.0)), at(900.0), "unten hinausragen darf es");
        // Darüber liegt noch ein Bildschirm: Dort ist es zu sehen
        assert_eq!(Screen { edge: [true, false, true], ..S }.reachable(at(-100.0)), at(-100.0));
    }

    #[test]
    fn die_vorschau_waechst_auf_und_verschwindet_wieder() {
        let (mut p, half) = (Preview::default(), Rect { x: 0.0, y: 0.0, w: 1280.0, h: 1392.0 });
        p.step(0.01, v(0.0, 700.0), None);
        assert_eq!(p.opacity, 0.0);
        for _ in 0..60 {
            p.step(0.004, v(0.0, 700.0), Some(half));
        }
        assert_eq!((p.opacity, p.rect), (1.0, Rect { x: 8.0, y: 8.0, w: 1264.0, h: 1376.0 }));
        for _ in 0..60 {
            p.step(0.004, v(300.0, 700.0), None);
        }
        assert_eq!(p.opacity, 0.0);
    }
}
