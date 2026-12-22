//! Verbindungen pro Server: gelerntes Limit und wie sich mehrere Downloads die Plaetze teilen.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Hat der Server beim Hochtasten eine Verbindung mehr angenommen, folgt die naechste nach
/// diesem Bruchteil der Frist.
const NEXT_STEP: u32 = 60;

pub(crate) type SharedHost = Arc<Mutex<Host>>;

#[derive(Default)]
pub(crate) struct Host {
    limit: Option<usize>,
    /// Ab dann darf eine Verbindung mehr als `limit` probiert werden
    retry_at: Option<Instant>,
    /// Verbindungen, die der Server gerade angenommen hat, ueber alle Downloads
    accepted: usize,
    /// Hoechstzahl gleichzeitig angenommener Verbindungen. Der Server kann nie mehr als sein
    /// Limit annehmen, daher ist das eine sichere Untergrenze, die bis zum echten Limit waechst.
    peak: usize,
    /// Zuletzt waren da `peak` Verbindungen angenommen
    peak_at: Option<Instant>,
    /// Laufende Downloads mit ihren gewuenschten Verbindungen, aelteste zuerst
    downloads: Vec<(u64, usize)>,
    next_id: u64,
}

impl Host {
    pub fn limit(&self) -> Option<usize> {
        self.limit
    }

    /// Der Server hat eine Verbindung angenommen.
    pub fn accept(&mut self, relearn: Duration) {
        self.accepted += 1;
        if self.accepted >= self.peak {
            self.peak = self.accepted;
            self.peak_at = Some(Instant::now());
        }
        if self.limit.is_some_and(|l| l < self.accepted) {
            self.limit = Some(self.accepted);
            self.retry_at = Some(Instant::now() + relearn / NEXT_STEP);
        }
    }

    pub fn release(&mut self) {
        if self.accepted == self.peak {
            self.peak_at = Some(Instant::now());
        }
        self.accepted -= 1;
    }

    /// Der Server lehnt ab, obwohl er diesen Download sonst bedient: Mehr als bisher
    /// gleichzeitig angenommen gibt es nicht.
    pub fn learn(&mut self, relearn: Duration) {
        let now = Instant::now();
        // So viele waren es lange nicht mehr, der Server ist wohl strenger geworden
        if self.accepted > 0 && self.peak_at.is_some_and(|t| now - t > relearn) {
            self.peak = self.accepted;
        }
        self.limit = Some(self.peak.max(1));
        self.retry_at = Some(now + relearn);
    }

    /// So viele Verbindungen darf dieser Download gerade haben, mindestens eine.
    /// Die Plaetze gehen reihum an alle, die noch welche wollen.
    pub fn share(&self, id: u64) -> usize {
        let want = |id| self.downloads.iter().find(|d| d.0 == id).map_or(1, |d| d.1);
        let Some(limit) = self.limit else { return want(id) };
        let mut left = limit + usize::from(self.retry_at.is_some_and(|t| t <= Instant::now()));
        let mut mine = 0;
        for round in 0..want(id) {
            for (other, _) in self.downloads.iter().filter(|d| d.1 > round) {
                if left == 0 {
                    return mine.max(1);
                }
                left -= 1;
                mine += usize::from(*other == id);
            }
        }
        mine.max(1)
    }
}

/// Meldet einen Download beim Server an, bis er endet.
pub(crate) struct Member {
    host: SharedHost,
    pub id: u64,
}

impl Member {
    pub fn new(host: &SharedHost, want: usize) -> Self {
        let mut h = host.lock().unwrap();
        let id = h.next_id;
        h.next_id += 1;
        h.downloads.push((id, want));
        Self { host: host.clone(), id }
    }
}

impl Drop for Member {
    fn drop(&mut self) {
        let mut h = self.host.lock().unwrap();
        h.downloads.retain(|d| d.0 != self.id);
        if h.downloads.is_empty() {
            h.peak = h.accepted; // der naechste Download misst neu, das Limit bleibt
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(600);

    fn shares(limit: Option<usize>, wants: &[usize]) -> Vec<usize> {
        let host = Host {
            limit,
            downloads: wants.iter().enumerate().map(|(i, w)| (i as u64, *w)).collect(),
            ..Default::default()
        };
        (0..wants.len() as u64).map(|id| host.share(id)).collect()
    }

    #[test]
    fn plaetze_werden_gerecht_verteilt() {
        assert_eq!(shares(None, &[8, 4]), [8, 4]);
        assert_eq!(shares(Some(4), &[8]), [4]);
        assert_eq!(shares(Some(4), &[8, 8]), [2, 2]);
        assert_eq!(shares(Some(5), &[8, 8]), [3, 2]);
        assert_eq!(shares(Some(6), &[8, 1, 8]), [3, 1, 2], "Rest geht an die, die mehr wollen");
        assert_eq!(shares(Some(2), &[8, 8, 8]), [1, 1, 1], "mindestens eine");
    }

    #[test]
    fn nach_der_frist_eine_verbindung_mehr() {
        let mut h = Host { downloads: vec![(0, 8), (1, 8)], ..Default::default() };
        h.accept(LONG);
        h.accept(LONG);
        h.learn(LONG);
        assert_eq!((h.limit(), h.share(0), h.share(1)), (Some(2), 1, 1));

        h.retry_at = Some(Instant::now());
        assert_eq!((h.share(0), h.share(1)), (2, 1), "nur einer probiert, nur eine mehr");
        h.learn(LONG);
        assert_eq!((h.limit(), h.share(0)), (Some(2), 1), "abgelehnt: wieder die ganze Frist");

        h.retry_at = Some(Instant::now());
        h.accept(LONG);
        assert_eq!((h.limit(), h.share(0)), (Some(3), 2));
        assert!(h.retry_at.unwrap() <= Instant::now() + LONG / NEXT_STEP, "nach Erfolg schneller weiter");
    }

    #[test]
    fn strengerer_server_senkt_das_limit_erst_nach_der_frist() {
        let mut h = Host { downloads: vec![(0, 8)], ..Default::default() };
        (0..4).for_each(|_| h.accept(LONG));
        (0..3).for_each(|_| h.release());
        h.learn(LONG);
        assert_eq!(h.limit(), Some(4), "eben waren es noch vier");

        std::thread::sleep(Duration::from_millis(20));
        h.learn(Duration::from_millis(10));
        assert_eq!(h.limit(), Some(1), "die vier sind zu lange her");
    }
}
