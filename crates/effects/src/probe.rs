//! Hilfen fuer Demo und Vorschau, in Velo nicht noetig.
use crate::physik::*;

pub fn png(pfad: &str, b: u32, h: u32, bgra: &[u8]) {
    let mut e = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(pfad).unwrap()), b, h);
    e.set_color(png::ColorType::Rgb);
    e.set_compression(png::Compression::Fast);
    let rgb: Vec<u8> = bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    e.write_header().unwrap().write_image_data(&rgb).unwrap();
}

/// Buntes Muster hinter dem Testfenster: macht Acrylic sichtbar und verdeckt den Schreibtisch auf den Bildern
pub fn tapete(b: i32, h: i32) -> Vec<u32> {
    let mut v = Vec::with_capacity((b * h) as usize);
    let kugeln = [(0.2, 0.25, 0.22, [255., 95., 140.]), (0.75, 0.2, 0.26, [70., 130., 255.]), (0.5, 0.65, 0.3, [255., 170., 70.]), (0.9, 0.8, 0.22, [60., 220., 170.]), (0.08, 0.85, 0.2, [150., 90., 255.])];
    for y in 0..h {
        for x in 0..b {
            let (fx, fy) = (x as f64 / b as f64, y as f64 / b as f64);
            let mut c = [28. + 40. * fx, 24. + 20. * fy, 70. + 60. * fy];
            for (kx, ky, r, f) in kugeln {
                let d = ((fx - kx).hypot(fy - ky * h as f64 / b as f64) - r) * b as f64;
                let a = (0.5 - d / 3.0).clamp(0.0, 1.0) * 0.8;
                for i in 0..3 {
                    c[i] += (f[i] * (1.0 + d / (r * b as f64) * 0.3) - c[i]) * a;
                }
            }
            if x % 80 == 0 || y % 80 == 0 {
                c = c.map(|k| k + 28.0);
            }
            let q = |k: f64| k.clamp(0.0, 255.0) as u32;
            v.push(q(c[0]) << 16 | q(c[1]) << 8 | q(c[2]));
        }
    }
    v
}

/// Fester Zeigerweg: Ruck nach rechts, Bogen nach unten, Schlenker, Loslassen in Bewegung
pub const DAUER: f64 = 2.0;
pub fn weg(t: f64) -> V {
    let p = [v(980., 280.), v(1010., 285.), v(1420., 330.), v(1500., 560.), v(1050., 700.), v(860., 520.), v(1120., 300.), v(1300., 460.), v(1290., 480.)];
    let s = (t / DAUER).clamp(0.0, 1.0) * (p.len() - 1) as f64;
    let i = (s as usize).min(p.len() - 2);
    let g = |k: isize| p[(i as isize + k).clamp(0, p.len() as isize - 1) as usize];
    let (a, b, c, d, f) = (g(-1), g(0), g(1), g(2), s - i as f64);
    // Catmull-Rom
    (b * 2.0 + (c - a) * f + (a * 2.0 - b * 5.0 + c * 4.0 - d) * (f * f) + (b * 3.0 - a - c * 3.0 + d) * (f * f * f)) * 0.5
}

