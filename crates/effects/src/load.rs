//! Rückfall bei Last: Stockt die Grafikkarte (Spiel, KI), zieht Velo normal, statt sichtbar zu hängen.
use std::time::{Duration, Instant};

const PHOTO: Duration = Duration::from_millis(40);
/// Bis zu dieser Größe gilt die Grenze. Ein maximiertes Fenster auf einem 4K-Schirm darf entsprechend länger brauchen.
const PIXELS: f64 = 2560.0 * 1440.0;
const FRAME: Duration = Duration::from_millis(30);
/// So viele langsame Bilder kurz hintereinander sind zu viel
const SLOW: u32 = 3;
/// Nach so vielen flüssigen Bildern ist ein Hänger vergessen. Ein langer Zug sammelt sonst einzelne an.
const SMOOTH: u32 = 60;
const PAUSE: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub struct Load {
    /// Dauer eines Bildes am Bildschirm. Mit 30 Hz sind 33 ms ganz normal.
    pub period: Duration,
    slow: u32,
    smooth: u32,
    told: bool,
    strikes: u32,
    until: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rest {
    /// einige Minuten Pause
    Until(Instant),
    /// bis Velo neu startet
    Session,
}

impl Load {
    /// Ein neuer Effekt beginnt
    pub fn begin(&mut self) {
        (self.slow, self.smooth, self.told) = (0, 0, false);
    }
    /// `true`: Das Foto hat zu lange gedauert.
    pub fn photo(&mut self, took: Duration, pixels: f64, now: Instant) -> bool {
        took > PHOTO.mul_f64((pixels / PIXELS).max(1.0)) && self.strike(now)
    }
    /// `true`: Es stockt, jetzt abbrechen. Meldet das je Effekt nur einmal.
    pub fn frame(&mut self, took: Duration, now: Instant) -> bool {
        if took <= FRAME.max(self.period.mul_f64(1.8)) {
            self.smooth += 1;
            if self.smooth >= SMOOTH {
                self.slow = 0;
            }
            return false;
        }
        self.smooth = 0;
        self.slow += 1;
        if self.slow < SLOW || self.told {
            return false;
        }
        self.told = true;
        self.strike(now)
    }
    fn strike(&mut self, now: Instant) -> bool {
        self.strikes += 1;
        self.until = now.checked_add(PAUSE);
        true
    }
    pub fn rest(&self, now: Instant) -> Option<Rest> {
        if self.strikes >= 2 {
            return Some(Rest::Session);
        }
        self.until.filter(|t| *t > now).map(Rest::Until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn langsames_foto_pausiert_und_beim_zweiten_mal_ist_schluss() {
        let (mut l, t) = (Load::default(), Instant::now());
        l.begin();
        assert!(!l.photo(39 * MS, 1e6, t) && l.rest(t).is_none());
        assert!(l.photo(41 * MS, 1e6, t));
        assert_eq!(l.rest(t), Some(Rest::Until(t + PAUSE)));
        let later = t + PAUSE + MS;
        assert_eq!(l.rest(later), None);
        l.begin();
        assert!(l.photo(90 * MS, 1e6, later));
        assert_eq!(l.rest(later + PAUSE * 100), Some(Rest::Session));
    }

    #[test]
    fn auf_4k_darf_das_foto_entsprechend_laenger_dauern() {
        let (mut l, t) = (Load::default(), Instant::now());
        let full = 3840.0 * 2160.0;
        assert!(!l.photo(80 * MS, full, t) && l.photo(95 * MS, full, t));
    }

    #[test]
    fn erst_mehrere_langsame_bilder_im_selben_effekt_zaehlen() {
        let (mut l, t) = (Load::default(), Instant::now());
        l.begin();
        assert!(!l.frame(31 * MS, t) && !l.frame(4 * MS, t) && !l.frame(300 * MS, t));
        l.begin();
        assert!(!l.frame(31 * MS, t) && !l.frame(31 * MS, t));
        assert_eq!(l.rest(t), None);
        assert!(l.frame(31 * MS, t));
        assert!(!l.frame(31 * MS, t), "nur einmal melden");
        assert!(matches!(l.rest(t), Some(Rest::Until(_))));
    }

    #[test]
    fn ein_bildschirm_mit_30_hz_gilt_nicht_als_ueberlastet() {
        let (mut l, t) = (Load { period: Duration::from_secs(1) / 30, ..Load::default() }, Instant::now());
        l.begin();
        assert!((0..90).all(|_| !l.frame(34 * MS, t)));
        assert!(!l.frame(70 * MS, t) && !l.frame(70 * MS, t) && l.frame(70 * MS, t), "echtes Stocken zaehlt weiter");
    }

    #[test]
    fn einzelne_haenger_in_einem_langen_zug_sind_keine_ueberlastung() {
        let (mut l, t) = (Load::default(), Instant::now());
        l.begin();
        for _ in 0..5 {
            assert!(!l.frame(40 * MS, t), "ein Haenger je Sekunde bricht den Zug ab");
            for _ in 0..140 {
                assert!(!l.frame(7 * MS, t));
            }
        }
        assert_eq!(l.rest(t), None);
    }
}
