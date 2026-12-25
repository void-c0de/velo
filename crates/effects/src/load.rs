//! Rückfall bei Last: Stockt die Grafikkarte (Spiel, KI), zieht Velo normal, statt sichtbar zu hängen.
use std::time::{Duration, Instant};

const PHOTO: Duration = Duration::from_millis(40);
const FRAME: Duration = Duration::from_millis(30);
/// So viele langsame Bilder in einem Effekt sind zu viel
const SLOW: u32 = 3;
const PAUSE: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub struct Load {
    slow: u32,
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
        self.slow = 0;
    }
    /// `true`: Das Foto hat zu lange gedauert.
    pub fn photo(&mut self, took: Duration, now: Instant) -> bool {
        took > PHOTO && self.strike(now)
    }
    /// `true`: Es stockt, jetzt abbrechen. Meldet das je Effekt nur einmal.
    pub fn frame(&mut self, took: Duration, now: Instant) -> bool {
        if took <= FRAME {
            return false;
        }
        self.slow += 1;
        self.slow == SLOW && self.strike(now)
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
        assert!(!l.photo(39 * MS, t) && l.rest(t).is_none());
        assert!(l.photo(41 * MS, t));
        assert_eq!(l.rest(t), Some(Rest::Until(t + PAUSE)));
        let later = t + PAUSE + MS;
        assert_eq!(l.rest(later), None);
        l.begin();
        assert!(l.photo(90 * MS, later));
        assert_eq!(l.rest(later + PAUSE * 100), Some(Rest::Session));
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
}
