//! Speed-Limiter (GCRA / Token-Bucket). Wird von allen Verbindungen eines Bereichs
//! (global oder pro Download) geteilt. Rate zur Laufzeit aenderbar, 0 = unbegrenzt.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::time::Instant;

/// So viel "Burst" ist erlaubt: Daten dieser Dauer duerfen ohne Warten durch.
const BURST: Duration = Duration::from_millis(250);

#[derive(Debug)]
pub struct RateLimiter {
    bps: AtomicU64,
    /// Theoretische Ankunftszeit: wann der Eimer wieder leer waere.
    tat: Mutex<Option<Instant>>,
}

impl RateLimiter {
    pub fn new(bps: u64) -> Self {
        Self { bps: AtomicU64::new(bps), tat: Mutex::new(None) }
    }

    pub fn unlimited() -> Self {
        Self::new(0)
    }

    pub fn set_rate(&self, bps: u64) {
        self.bps.store(bps, Ordering::Relaxed);
        *self.tat.lock().unwrap() = None;
    }

    pub fn rate(&self) -> u64 {
        self.bps.load(Ordering::Relaxed)
    }

    /// Reserviert `n` Bytes und wartet, bis sie durchgelassen werden duerfen.
    pub async fn acquire(&self, n: u64) {
        let wait = self.reserve(n);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    fn reserve(&self, n: u64) -> Duration {
        let bps = self.rate();
        if bps == 0 || n == 0 {
            return Duration::ZERO;
        }
        let now = Instant::now();
        let cost = Duration::from_secs_f64(n as f64 / bps as f64);
        let mut tat = self.tat.lock().unwrap();
        let start = match *tat {
            Some(t) if t > now => t,
            _ => now,
        };
        let new_tat = start + cost;
        *tat = Some(new_tat);
        (new_tat - now).saturating_sub(BURST)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn haelt_die_rate_ein() {
        let l = RateLimiter::new(100_000); // 100 kB/s
        let t0 = Instant::now();
        for _ in 0..50 {
            l.acquire(10_000).await; // 500 kB gesamt
        }
        let secs = t0.elapsed().as_secs_f64();
        // 5 s minus Burst
        assert!((4.7..=5.05).contains(&secs), "dauerte {secs} s");
    }

    #[tokio::test(start_paused = true)]
    async fn unbegrenzt_wartet_nie() {
        let l = RateLimiter::unlimited();
        let t0 = Instant::now();
        for _ in 0..1000 {
            l.acquire(1 << 20).await;
        }
        assert_eq!(t0.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn rate_zur_laufzeit_aenderbar() {
        let l = RateLimiter::new(10_000);
        l.set_rate(1_000_000);
        let t0 = Instant::now();
        for _ in 0..10 {
            l.acquire(100_000).await; // 1 MB bei 1 MB/s
        }
        let secs = t0.elapsed().as_secs_f64();
        assert!((0.7..=1.05).contains(&secs), "dauerte {secs} s");
    }
}
