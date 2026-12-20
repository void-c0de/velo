//! Lastet die Leitung aus: startet weitere Downloads, solange das Gesamttempo dadurch steigt.
//!
//! Viele Hoster drosseln pro Datei. Dann hilft nur, mehr Dateien gleichzeitig zu laden. Bringt es
//! nichts (Leitung voll, Limit pro IP, Tempolimit), geht es auf den vorherigen Stand zurueck.

use std::time::{Duration, Instant};

/// Obergrenze, gleich dem Hoechstwert in den Einstellungen.
pub const MAX: usize = 20;
/// Neue Downloads brauchen Zeit, bis sie ihr Tempo erreichen.
const SETTLE: f64 = 3.0;
const MEASURE: f64 = 5.0;
/// So viel vom erwarteten Zuwachs muss ankommen, damit es sich lohnt.
const MIN_GAIN: f64 = 0.3;
const PAUSE: Duration = Duration::from_secs(60);
const MAX_PAUSE: Duration = Duration::from_secs(600);

#[derive(Debug)]
pub struct Auto {
    base: usize,
    limit: usize,
    /// Stand vor dem letzten Versuch: (Grenze, Bytes/s)
    before: Option<(usize, f64)>,
    full_secs: f64,
    secs: f64,
    bytes: f64,
    pause: Duration,
    pause_until: Option<Instant>,
}

impl Auto {
    pub fn new(base: usize) -> Self {
        let base = base.max(1);
        Self { base, limit: base, before: None, full_secs: 0.0, secs: 0.0, bytes: 0.0, pause: PAUSE, pause_until: None }
    }

    /// Erlaubte Downloads. Aendert der Nutzer seine Vorgabe, beginnt alles neu.
    pub fn limit(&mut self, base: usize) -> usize {
        if base.max(1) != self.base {
            *self = Self::new(base);
        }
        self.limit
    }

    fn restart_measurement(&mut self) {
        (self.full_secs, self.secs, self.bytes) = (0.0, 0.0, 0.0);
    }

    fn back_off(&mut self, to: usize, now: Instant) {
        self.limit = to.max(self.base);
        self.before = None;
        self.pause_until = Some(now + self.pause);
        self.pause = (self.pause * 2).min(MAX_PAUSE);
        self.restart_measurement();
    }

    /// Ein Server bremst wegen zu vieler Verbindungen.
    pub fn throttled(&mut self, now: Instant) {
        if self.pause_until.is_none_or(|t| now >= t) || self.limit > self.base {
            let to = self.before.map_or(self.base, |(limit, _)| limit);
            self.back_off(to, now);
        }
    }

    /// Messwerte seit dem letzten Aufruf. `waiting` wird nur gefragt, wenn es darauf ankommt.
    /// Liefert true, wenn jetzt mehr Downloads starten duerfen.
    pub fn measure(&mut self, now: Instant, dt: f64, bytes: u64, running: usize, waiting: impl FnOnce() -> bool) -> bool {
        if running == 0 {
            *self = Self::new(self.base);
            return false;
        }
        // Nur werten, wenn alle Plaetze belegt sind: sonst fehlt der Vergleich
        if running < self.limit || self.pause_until.is_some_and(|t| now < t) {
            return false;
        }
        self.full_secs += dt;
        if self.full_secs < SETTLE {
            return false;
        }
        self.secs += dt;
        self.bytes += bytes as f64;
        if self.secs < MEASURE {
            return false;
        }
        let speed = self.bytes / self.secs;
        self.restart_measurement();
        if let Some((limit, old)) = self.before.take() {
            let expected = old * (self.limit - limit) as f64 / limit as f64;
            if speed < old + expected * MIN_GAIN {
                self.back_off(limit, now);
                return false;
            }
            self.pause = PAUSE;
        }
        if self.limit >= MAX || speed <= 0.0 || !waiting() {
            return false;
        }
        self.before = Some((self.limit, speed));
        self.limit = (self.limit + (self.limit / 2).max(1)).min(MAX);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spielt `secs` Sekunden durch. `speed(n)`: Gesamttempo bei n Downloads.
    fn run(a: &mut Auto, t: &mut Instant, secs: u32, waiting: bool, speed: impl Fn(usize) -> f64) -> usize {
        let mut most = 0;
        for _ in 0..secs * 10 {
            *t += Duration::from_millis(100);
            let n = a.limit;
            most = most.max(n);
            a.measure(*t, 0.1, (speed(n) * 0.1) as u64, n, || waiting);
        }
        most
    }

    const MB: f64 = 1e6;

    #[test]
    fn hoster_drosselt_pro_datei_dann_laufen_mehr_gleichzeitig() {
        let (mut a, mut t) = (Auto::new(4), Instant::now());
        run(&mut a, &mut t, 60, true, |n| n as f64 * 7.0 * MB);
        assert_eq!(a.limit, MAX);
    }

    #[test]
    fn volle_leitung_wird_nicht_weiter_aufgeteilt() {
        let (mut a, mut t) = (Auto::new(4), Instant::now());
        // 1 Gbit/s, jede Datei allein 12 MB/s: ab rund 10 Downloads ist Schluss
        run(&mut a, &mut t, 60, true, |n| (n as f64 * 12.0 * MB).min(120.0 * MB));
        assert!((9..=13).contains(&a.limit), "{}", a.limit);
        // Schon mit der Vorgabe voll: bleibt dabei
        let mut b = Auto::new(4);
        run(&mut b, &mut t, 30, true, |_| 120.0 * MB);
        assert_eq!(b.limit, 4);
    }

    #[test]
    fn ohne_wartende_downloads_bleibt_alles_wie_es_ist() {
        let (mut a, mut t) = (Auto::new(4), Instant::now());
        run(&mut a, &mut t, 60, false, |n| n as f64 * MB);
        assert_eq!(a.limit, 4);
    }

    #[test]
    fn nach_einem_fehlversuch_wird_immer_seltener_probiert() {
        let (mut a, mut t) = (Auto::new(4), Instant::now());
        run(&mut a, &mut t, 20, true, |_| MB);
        assert_eq!((a.limit, a.pause), (4, PAUSE * 2));
        assert_eq!(run(&mut a, &mut t, 50, true, |_| MB), 4, "Pause missachtet");
        run(&mut a, &mut t, 40, true, |_| MB);
        assert_eq!((a.limit, a.pause), (4, PAUSE * 4));
    }

    #[test]
    fn bremst_der_server_geht_es_auf_den_letzten_guten_stand() {
        let (mut a, mut t) = (Auto::new(4), Instant::now());
        run(&mut a, &mut t, 9, true, |n| n as f64 * MB);
        assert_eq!(a.limit, 6);
        a.throttled(t);
        assert_eq!(a.limit, 4);
        run(&mut a, &mut t, 50, true, |n| n as f64 * MB);
        assert_eq!(a.limit, 4);
    }

    #[test]
    fn neue_vorgabe_und_leere_liste_setzen_zurueck() {
        let (mut a, mut t) = (Auto::new(4), Instant::now());
        run(&mut a, &mut t, 60, true, |n| n as f64 * MB);
        assert_eq!(a.limit(2), 2);
        run(&mut a, &mut t, 60, true, |n| n as f64 * MB);
        a.measure(t, 0.1, 0, 0, || true);
        assert_eq!(a.limit, 2);
    }
}
