//! Verbindungen pro Server: gelernte Limits und wie sich mehrere Downloads die Plaetze teilen.
//!
//! Server begrenzen pro Datei oder ueber alle Verbindungen zusammen. Deshalb gilt ein gelerntes
//! Limit zuerst fuer jeden Download einzeln. Geteilt wird erst, wenn einer abgelehnt wird,
//! waehrend andere Plaetze belegen.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Hat der Server beim Hochtasten eine Verbindung mehr angenommen, folgt die naechste nach
/// diesem Bruchteil der Frist.
const NEXT_STEP: u32 = 60;
/// So lange kann ein Server beendete Verbindungen noch mitzaehlen. Lehnt er in dieser Zeit ab,
/// gilt weiter, was er eben noch annahm.
const LINGER: Duration = Duration::from_secs(10);

pub(crate) type SharedHost = Arc<Mutex<Host>>;

struct Limit {
    n: usize,
    /// Ab dann darf eine Verbindung mehr probiert werden
    retry_at: Instant,
}

impl Limit {
    fn new(n: usize, wait: Duration) -> Self {
        Self { n, retry_at: Instant::now() + wait }
    }

    fn due(&self) -> bool {
        self.retry_at <= Instant::now()
    }
}

struct Entry {
    id: u64,
    /// Gewuenschte Verbindungen
    want: usize,
    /// Verbindungen, die der Server gerade angenommen hat
    accepted: usize,
    /// Der Server hat diesem Download schon einmal geantwortet
    served: bool,
}

#[derive(Default)]
pub(crate) struct Host {
    /// So viele nimmt der Server von einem Download
    each: Option<Limit>,
    /// `each` stammt aus einem Gedraenge: Vielleicht belegten nur andere die uebrigen Plaetze
    crowded: bool,
    /// So viele nimmt er von allen zusammen. Nur bekannt, solange sich mehrere darum streiten.
    total: Option<Limit>,
    /// Hoechstzahl gleichzeitig angenommener Verbindungen eines Downloads
    peak: usize,
    /// Zuletzt waren da `peak` Verbindungen angenommen
    peak_at: Option<Instant>,
    /// Zuletzt endete da ein Download
    left_at: Option<Instant>,
    /// Laufende Downloads, aelteste zuerst
    downloads: Vec<Entry>,
    next_id: u64,
}

impl Host {
    pub fn limit(&self) -> Option<usize> {
        self.each.as_ref().map(|l| l.n)
    }

    pub fn served(&self, id: u64) -> bool {
        self.downloads.iter().any(|d| d.id == id && d.served)
    }

    /// Diesem Download hat der Server geantwortet, ohne dass dafuer etwas weiterlaeuft.
    pub fn answered(&mut self, id: u64) {
        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
            d.served = true;
        }
    }

    /// Hat ein laufender Download mehr als eine Verbindung, von denen er abgeben koennte?
    pub fn can_give(&self) -> bool {
        self.downloads.iter().any(|d| d.accepted > 1)
    }

    /// Verbindungen aller Downloads, die der Server gerade angenommen hat
    pub fn accepted(&self) -> usize {
        self.downloads.iter().map(|d| d.accepted).sum()
    }

    /// Der Server hat eine Verbindung angenommen.
    pub fn accept(&mut self, id: u64, relearn: Duration) {
        let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) else { return };
        d.accepted += 1;
        d.served = true;
        let mine = d.accepted;
        if mine >= self.peak {
            self.peak = mine;
            self.peak_at = Some(Instant::now());
        }
        let all = self.accepted();
        let next = relearn / NEXT_STEP;
        let each_next = if self.crowded { Duration::ZERO } else { next };
        for (limit, n, wait) in [(&mut self.each, mine, each_next), (&mut self.total, all, next)] {
            if limit.as_ref().is_some_and(|l| l.n < n) {
                *limit = Some(Limit::new(n, wait));
            }
        }
    }

    pub fn release(&mut self, id: u64) {
        let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) else { return };
        if d.accepted == self.peak {
            self.peak_at = Some(Instant::now());
        }
        d.accepted -= 1;
    }

    /// Der Server lehnt eine Verbindung dieses Downloads ab, bei `firm` schon laenger. Wie viele
    /// darf der Download jetzt noch haben?
    pub fn refuse(&mut self, id: u64, firm: bool, relearn: Duration) -> usize {
        // Endete eben ein anderer, zaehlt der Server dessen Verbindungen vielleicht noch mit
        let just_left = self.left_at.is_some_and(|t| t.elapsed() < LINGER);
        let wait = if just_left { relearn / NEXT_STEP } else { relearn };
        // Andere belegen auch dann Plaetze, wenn Velo gerade keine zaehlt (zwischen zwei Stuecken)
        let alone = self.downloads.len() < 2;
        for l in [&mut self.each, &mut self.total].into_iter().flatten() {
            if l.due() {
                l.retry_at = Instant::now() + wait; // Versuch gescheitert
            }
        }
        let Some(d) = self.downloads.iter().find(|d| d.id == id) else { return 1 };
        let (mine, want, served) = (d.accepted, d.want, d.served);
        let all = self.accepted();
        if alone {
            self.crowded = false;
        }
        if mine == 0 && (all > 0 || !served) {
            // Ueber die Grenze pro Download sagt das nichts. Belegen andere die Plaetze, geben
            // sie welche ab, und bleibt es dabei, noch mehr: Velo zaehlt eine Verbindung auch
            // dann noch mit, wenn es nur noch aus dem Puffer liest.
            match &self.total {
                None if all > 0 => self.total = Some(Limit::new(all, relearn)),
                Some(l) if firm => self.total = Some(Limit::new((l.n - 1).clamp(1, all.max(1)), relearn)),
                _ => {}
            }
            return 1; // eine Verbindung versucht es weiter
        }
        match &self.each {
            None => {
                let most = self.downloads.iter().map(|d| d.accepted).max().unwrap_or(0);
                if most > 0 && self.peak_at.is_some_and(|t| t.elapsed() > LINGER) {
                    self.peak = most;
                }
                self.each = Some(Limit::new(self.peak.max(1), wait));
                self.crowded = !alone;
            }
            // Der Server ist strenger als gedacht. Jede ueberzaehlige Verbindung meldet sich
            // einzeln, daher immer nur eine weniger.
            Some(l) if firm && mine > 0 && mine < l.n.min(want) => {
                if all == mine {
                    self.each = Some(Limit::new(l.n.min(want) - 1, relearn));
                } else {
                    let n = self.total.as_ref().map_or(all, |t| (t.n - 1).max(all));
                    self.total = Some(Limit::new(n, relearn));
                }
            }
            _ => {}
        }
        self.share(id)
    }

    /// So viele Verbindungen darf dieser Download gerade haben, mindestens eine.
    pub fn share(&self, id: u64) -> usize {
        // Ist die Frist um, probiert nur einer eine Verbindung mehr
        let tries = self
            .each
            .as_ref()
            .filter(|l| l.due())
            .and_then(|l| self.downloads.iter().find(|d| d.want > l.n))
            .map(|d| d.id);
        let cap = |d: &Entry| self.each.as_ref().map_or(d.want, |l| d.want.min(l.n + usize::from(tries == Some(d.id))));
        let own = self.downloads.iter().find(|d| d.id == id).map_or(1, cap);
        let Some(total) = &self.total else { return own };
        // Die Plaetze gehen reihum an alle, die noch welche wollen
        let mut left = total.n + usize::from(total.due());
        let mut mine = 0;
        for round in 0..own {
            for d in self.downloads.iter().filter(|d| cap(d) > round) {
                if left == 0 {
                    return mine.max(1);
                }
                left -= 1;
                mine += usize::from(d.id == id);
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
        h.downloads.push(Entry { id, want, accepted: 0, served: false });
        Self { host: host.clone(), id }
    }

    pub fn answered(&self) {
        self.host.lock().unwrap().answered(self.id);
    }

    pub fn refuse(&self, firm: bool, relearn: Duration) {
        self.host.lock().unwrap().refuse(self.id, firm, relearn);
    }
}

impl Drop for Member {
    fn drop(&mut self) {
        let mut h = self.host.lock().unwrap();
        let served = h.served(self.id);
        h.downloads.retain(|d| d.id != self.id);
        h.left_at = Some(Instant::now());
        // Kein Streit mehr. Oder der Download wurde nie bedient, dann lag es nicht an den Plaetzen.
        if h.downloads.len() < 2 || !served {
            h.total = None;
        }
        // Plaetze sind frei geworden: nachsehen, ob doch mehr geht
        if h.crowded {
            if h.downloads.is_empty() {
                h.each = None;
                h.crowded = false;
            } else if let Some(l) = &mut h.each {
                l.retry_at = Instant::now();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(600);

    /// Downloads mit (gewuenschten, angenommenen) Verbindungen
    fn host(downloads: &[(usize, usize)]) -> Host {
        let mut h = Host::default();
        for (id, &(want, accepted)) in (0..).zip(downloads) {
            h.downloads.push(Entry { id, want, accepted: 0, served: false });
            (0..accepted).for_each(|_| h.accept(id, LONG));
        }
        h
    }

    fn shares(h: &Host) -> Vec<usize> {
        h.downloads.iter().map(|d| h.share(d.id)).collect()
    }

    fn shared(total: usize, wants: &[usize]) -> Vec<usize> {
        let mut h = host(&wants.iter().map(|w| (*w, 0)).collect::<Vec<_>>());
        h.total = Some(Limit::new(total, LONG));
        shares(&h)
    }

    #[test]
    fn plaetze_werden_gerecht_verteilt() {
        assert_eq!(shares(&host(&[(8, 0), (4, 0)])), [8, 4], "nichts gelernt");
        assert_eq!(shared(4, &[8]), [4]);
        assert_eq!(shared(4, &[8, 8]), [2, 2]);
        assert_eq!(shared(5, &[8, 8]), [3, 2]);
        assert_eq!(shared(6, &[8, 1, 8]), [3, 1, 2], "Rest geht an die, die mehr wollen");
        assert_eq!(shared(2, &[8, 8, 8]), [1, 1, 1], "mindestens eine");
    }

    #[test]
    fn limit_eines_downloads_gilt_fuer_jeden_einzeln() {
        let mut h = host(&[(8, 4), (8, 0), (2, 0)]);
        assert_eq!(h.refuse(0, false, LONG), 4);
        assert_eq!((h.limit(), shares(&h)), (Some(4), vec![4, 4, 2]));
    }

    #[test]
    fn geht_einer_leer_aus_geben_die_anderen_ab() {
        let mut h = host(&[(8, 8), (8, 0)]);
        assert_eq!(h.refuse(1, false, LONG), 1);
        assert_eq!((h.limit(), shares(&h)), (None, vec![4, 4]));
        // Zu hoch gezaehlt: Der Server hat in Wirklichkeit weniger Plaetze
        h.refuse(1, false, LONG);
        assert_eq!(shares(&h), [4, 4], "erst einmal abwarten");
        (0..5).for_each(|_| h.release(0));
        h.refuse(1, true, LONG);
        assert_eq!(shares(&h), [2, 1]);
    }

    #[test]
    fn nie_bedienter_download_hinterlaesst_kein_limit() {
        let shared = SharedHost::default();
        let all: Vec<_> = (0..3).map(|_| Member::new(&shared, 8)).collect();
        let [a, b, c] = <[Member; 3]>::try_from(all).ok().unwrap();
        let mut h = shared.lock().unwrap();
        h.accept(a.id, LONG);
        h.accept(b.id, LONG);
        h.refuse(c.id, false, LONG);
        assert_eq!(shares(&h), [1, 1, 1]);
        drop(h);
        drop(c);
        assert_eq!(shares(&shared.lock().unwrap()), [8, 8]);
    }

    #[test]
    fn limit_aus_dem_gedraenge_wird_gleich_wieder_geprueft() {
        let shared = SharedHost::default();
        let (a, b) = (Member::new(&shared, 8), Member::new(&shared, 8));
        let mut h = shared.lock().unwrap();
        h.accept(a.id, LONG);
        h.accept(b.id, LONG);
        assert_eq!(h.refuse(a.id, false, LONG), 1);
        h.release(b.id);
        drop(h);
        drop(b);
        let mut h = shared.lock().unwrap();
        for n in 2..=4 {
            assert_eq!(h.share(a.id), n, "sofort eine nach der anderen");
            h.accept(a.id, LONG);
        }
        assert_eq!(h.refuse(a.id, false, LONG), 4, "allein abgelehnt: das ist die Grenze");
        drop(h);
        drop(a);
        assert_eq!(shared.lock().unwrap().limit(), Some(4));
    }

    /// Beendet Velo einen Download, zaehlt der Server dessen Verbindungen noch kurz mit.
    #[test]
    fn abgelehnt_gleich_nach_einem_ende_gilt_nur_kurz() {
        let shared = SharedHost::default();
        let (a, b) = (Member::new(&shared, 8), Member::new(&shared, 8));
        let mut h = shared.lock().unwrap();
        h.accept(a.id, LONG);
        h.accept(b.id, LONG);
        h.refuse(a.id, false, LONG);
        h.release(b.id);
        drop(h);
        drop(b);
        let mut h = shared.lock().unwrap();
        assert_eq!(h.refuse(a.id, false, LONG), 1);
        assert!(h.each.as_ref().unwrap().retry_at <= Instant::now() + LONG / NEXT_STEP, "bleibt bei einer Verbindung");
        // Spaeter abgelehnt: Das ist die Grenze
        h.left_at = Instant::now().checked_sub(LINGER * 2);
        h.each.as_mut().unwrap().retry_at = Instant::now();
        h.refuse(a.id, false, LONG);
        assert!(h.each.as_ref().unwrap().retry_at > Instant::now() + LONG / 2);
    }

    /// Der andere ist gerade zwischen zwei Stuecken: Velo zaehlt nichts, der Server schon.
    #[test]
    fn gedraenge_auch_wenn_der_andere_gerade_nichts_belegt() {
        let shared = SharedHost::default();
        let (a, b) = (Member::new(&shared, 8), Member::new(&shared, 8));
        let mut h = shared.lock().unwrap();
        h.accept(a.id, LONG);
        h.accept(b.id, LONG);
        h.release(b.id);
        assert_eq!(h.refuse(a.id, false, LONG), 1);
        drop(h);
        drop(b);
        assert_eq!(shared.lock().unwrap().share(a.id), 2, "der Platz von B ist frei");
    }

    #[test]
    fn nach_der_frist_eine_verbindung_mehr() {
        let mut h = host(&[(8, 2), (8, 2)]);
        h.refuse(0, false, LONG);
        assert_eq!(shares(&h), [2, 2]);

        h.each.as_mut().unwrap().retry_at = Instant::now();
        assert_eq!(shares(&h), [3, 2], "nur einer probiert, nur eine mehr");
        assert_eq!(h.refuse(0, false, LONG), 2, "abgelehnt: wieder die ganze Frist");

        h.each.as_mut().unwrap().retry_at = Instant::now();
        h.accept(0, LONG);
        assert_eq!(h.limit(), Some(3));
        assert!(h.each.unwrap().retry_at <= Instant::now() + LONG / NEXT_STEP, "nach Erfolg schneller weiter");
    }

    #[test]
    fn auch_geteilte_plaetze_werden_nach_der_frist_mehr() {
        let mut h = host(&[(8, 4), (8, 0)]);
        h.refuse(1, false, LONG);
        h.total.as_mut().unwrap().retry_at = Instant::now();
        assert_eq!(shares(&h), [3, 2]);
        h.refuse(0, false, LONG);
        assert_eq!(shares(&h), [2, 2]);
    }

    #[test]
    fn ablehnungen_verlaengern_die_frist_nicht() {
        let mut h = host(&[(8, 4)]);
        h.refuse(0, false, LONG);
        let at = h.each.as_ref().unwrap().retry_at;
        h.refuse(0, false, LONG);
        assert_eq!(h.each.unwrap().retry_at, at);
    }

    #[test]
    fn strengerer_server_senkt_das_limit_erst_nach_mehreren_ablehnungen() {
        let mut h = host(&[(8, 4)]);
        h.refuse(0, false, LONG);
        (0..2).for_each(|_| h.release(0));
        assert_eq!(h.refuse(0, false, LONG), 4, "eben waren es noch vier");
        assert_eq!(h.refuse(0, true, LONG), 3, "eine weniger je Verbindung");
        assert_eq!(h.refuse(0, true, LONG), 2);
        assert_eq!(h.refuse(0, true, LONG), 2, "zwei nimmt er ja an");
    }

    #[test]
    fn direkt_nach_dem_letzten_download_zaehlt_noch_dessen_hoechstzahl() {
        let mut h = host(&[(8, 8)]);
        (0..7).for_each(|_| h.release(0));
        h.refuse(0, false, LONG);
        assert_eq!(h.limit(), Some(8), "der Server zaehlt die alten Verbindungen noch mit");

        let mut h = host(&[(8, 8)]);
        (0..7).for_each(|_| h.release(0));
        h.peak_at = Instant::now().checked_sub(LINGER * 2);
        h.refuse(0, false, LONG);
        assert_eq!(h.limit(), Some(1), "die acht sind zu lange her");
    }
}
