//! Was alle Effekte gemeinsam haben. Ein neuer Effekt ist ein Modul mit einem Typ, der `Effect` erfüllt: `place` ist seine
//! Bewegung, `shader` seine Farbe. Netz, Bildtakt, Tarnen und Rückfall übernimmt die Ebene (`layer`).
use crate::geometry::V;

/// Wie das ganze Bild gerade aussieht
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub opacity: f64,
    pub shadow: f64,
    /// Fortschritt für den Shader, 0 bis 1
    pub progress: f64,
}

pub trait Effect {
    /// HLSL mit `float4 paint(P p)`, Ergebnis mit vormultipliziertem Alpha. `body(p)` und `shade(p)` liefern Fenster und
    /// Schatten, alle Werte stehen in `C` (siehe `renderer::COMMON`).
    fn shader(&self) -> &'static str {
        PLAIN
    }
    /// `dt` Sekunden weiter. `false`: fertig.
    fn step(&mut self, dt: f64) -> bool;
    /// Wohin gehört dieser Punkt des Fensterbilds? In Pixeln, im Schattenrand auch außerhalb. Dazu die Aufhellung.
    fn place(&self, at: V) -> (V, f64);
    fn look(&self) -> Look {
        Look { opacity: 1.0, shadow: 1.0, progress: 0.0 }
    }
}

/// Fenster und Schatten, wie sie sind
pub const PLAIN: &str = "
float4 paint(P p) {
  float4 b = body(p);
  return float4(b.rgb, b.a + shade(p) * (1 - b.a));
}";

/// Wird beim Anlegen der Ebene übersetzt, damit der erste Einsatz nicht stockt. Fehlt hier einer, passiert es eben dann.
pub const SHADERS: [&str; 3] = [PLAIN, crate::burn::SHADER, crate::snap::SHADER];

/// Fortschritt eines Effekts mit fester Dauer
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub progress: f64,
    seconds: f64,
}
impl Clock {
    pub fn new(seconds: f64) -> Self {
        Clock { progress: 0.0, seconds }
    }
    pub fn step(&mut self, dt: f64) -> bool {
        self.progress = (self.progress + dt / self.seconds).min(1.0);
        self.progress < 1.0
    }
}
