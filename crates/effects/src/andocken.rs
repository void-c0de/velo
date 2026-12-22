//! Ersatz fuer Aero Snap: Wohin gehoert das Fenster, wenn der Zeiger hier loslaesst? Reine Rechnung.
use crate::physik::{Rechteck, V};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Andocken {
    Nein,
    Maximieren,
    Platz(Rechteck),
}

/// `schirm` ist der ganze Bildschirm unter dem Zeiger, `arbeit` seine Flaeche ohne Taskleiste.
/// `kante[links, oben, rechts]`: Dort grenzt kein weiterer Bildschirm an.
pub fn andocken(z: V, schirm: Rechteck, arbeit: Rechteck, kante: [bool; 3], skala: f64) -> Andocken {
    let nah = 2.0 * skala;
    let ecke = 80.0 * skala;
    let links = kante[0] && z.x < schirm.x + nah;
    let rechts = kante[2] && z.x >= schirm.x + schirm.b - nah;
    let oben = kante[1] && z.y < schirm.y + nah;
    if !(links || rechts) {
        return if oben { Andocken::Maximieren } else { Andocken::Nein };
    }
    let mut r = Rechteck { b: (arbeit.b / 2.0).floor(), ..arbeit };
    if rechts {
        r.x = arbeit.x + arbeit.b - r.b;
    }
    let halb = (arbeit.h / 2.0).floor();
    if z.y < arbeit.y + ecke {
        r.h = halb;
    } else if z.y > arbeit.y + arbeit.h - ecke {
        r.y = arbeit.y + arbeit.h - halb;
        r.h = halb;
    }
    Andocken::Platz(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physik::v;
    const S: Rechteck = Rechteck { x: 0.0, y: 0.0, b: 2560.0, h: 1440.0 };
    const A: Rechteck = Rechteck { x: 0.0, y: 0.0, b: 2560.0, h: 1392.0 };
    const FREI: [bool; 3] = [true; 3];

    #[test]
    fn mitte_oben_seiten_und_ecken() {
        assert_eq!(andocken(v(900.0, 300.0), S, A, FREI, 1.0), Andocken::Nein);
        assert_eq!(andocken(v(900.0, 0.0), S, A, FREI, 1.0), Andocken::Maximieren);
        assert_eq!(andocken(v(0.0, 700.0), S, A, FREI, 1.0), Andocken::Platz(Rechteck { x: 0.0, y: 0.0, b: 1280.0, h: 1392.0 }));
        assert_eq!(andocken(v(2559.0, 1430.0), S, A, FREI, 1.0), Andocken::Platz(Rechteck { x: 1280.0, y: 696.0, b: 1280.0, h: 696.0 }));
    }

    #[test]
    fn an_der_naht_zum_nachbarschirm_dockt_nichts_an() {
        assert_eq!(andocken(v(2559.0, 700.0), S, A, [true, true, false], 1.0), Andocken::Nein);
    }
}
