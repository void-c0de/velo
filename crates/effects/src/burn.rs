//! Verbrennen: Eine Glutkante frisst das Fenster beim Schließen von unten nach oben auf.
use crate::{effect::{Clock, Effect, Look}, geometry::*};

pub const SECONDS: f64 = 0.9;

pub struct Burn {
    window: Rect,
    image: (f64, f64),
    clock: Clock,
}

impl Burn {
    pub fn new(window: Rect, image: (f64, f64)) -> Self {
        Burn { window, image, clock: Clock::new(SECONDS) }
    }
}

impl Effect for Burn {
    fn shader(&self) -> &'static str {
        SHADER
    }
    fn step(&mut self, dt: f64) -> bool {
        self.clock.step(dt)
    }
    fn place(&self, at: V) -> (V, f64) {
        let r = self.window;
        (v(r.x + at.x * r.w / self.image.0.max(1.0), r.y + at.y * r.h / self.image.1.max(1.0)), 0.0)
    }
    fn look(&self) -> Look {
        Look { opacity: 1.0, shadow: 1.0, progress: self.clock.progress }
    }
}

pub const SHADER: &str = "
float hash(float2 p) { p = frac(p * float2(123.34, 456.21)); p += dot(p, p + 45.32); return frac(p.x * p.y); }
float noise(float2 p) {
  float2 i = floor(p), f = frac(p); f = f * f * (3 - 2 * f);
  return lerp(lerp(hash(i), hash(i + float2(1, 0)), f.x), lerp(hash(i + float2(0, 1)), hash(i + float2(1, 1)), f.x), f.y);
}
float fbm(float2 p) {
  float s = 0, a = 0.5;
  for (int i = 0; i < 6; i++) { s += a * noise(p); p = float2(1.6 * p.x - 1.2 * p.y, 1.2 * p.x + 1.6 * p.y) + 7.3; a *= 0.5; }
  return s;
}
float4 paint(P p) {
  float2 uv = p.at / image;
  float n = fbm(uv * float2(7, 5) + 3);
  // Abstand zur Glutkante: darüber steht das Fenster noch, darunter ist es weg
  float d = 1 - uv.y + (n - 0.5) * 0.34 - (progress * 1.5 - 0.2);
  float ahead = max(d, 0);
  float4 rest = body(p) * smoothstep(0, 0.006, d);
  rest.rgb *= 1 - 0.85 * exp(-ahead * 13);
  rest.rgb += exp(-ahead * 34) * rest.a * float3(1.6, 0.62, 0.12);
  // Unter dem verbrannten Teil gibt es keinen Schatten mehr
  rest.a += shade(p) * smoothstep(0, 0.12, d) * (1 - progress) * (1 - rest.a);
  float f = fbm(float2(uv.x * 13, uv.y * 7 + time * 3.2)) * smoothstep(0.17, 0, -d) * smoothstep(-0.03, 0.012, -d);
  // Außerhalb des Fensters laufen die Flammen aus, statt an einer Kante zu enden
  float2 out_ = max(-p.at, p.at - image) / scale;
  f *= smoothstep(1, 0, max(out_.x / 14, out_.y / 40));
  f = smoothstep(0.16, 0.62, f * 1.35) * smoothstep(1, 0.76, progress);
  float3 fire = lerp(float3(0.95, 0.16, 0.02), float3(1, 0.86, 0.36), smoothstep(0.1, 0.9, f));
  return rest + float4(fire * f * 1.5, f * 0.55);
}";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dauert_rund_0_9_s_und_das_fenster_steht_still() {
        let mut b = Burn::new(Rect { x: 10.0, y: 20.0, w: 300.0, h: 200.0 }, (300.0, 200.0));
        let mut time = 0.0;
        while b.step(1.0 / 60.0) {
            assert_eq!(b.place(v(300.0, 0.0)).0, v(310.0, 20.0));
            time += 1.0 / 60.0;
        }
        assert!((0.85..0.95).contains(&time), "{time}");
        assert_eq!(b.look().progress, 1.0);
    }
}
