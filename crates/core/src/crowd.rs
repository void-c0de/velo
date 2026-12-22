//! Belegt Velo die Plaetze eines Servers selbst, fragen die naechsten von dort nacheinander.
//!
//! So belegt ein voller Server hoechstens einen von Velos Plaetzen mit Nachfragen, und er wird
//! nicht mit der ganzen Warteschlange abgefragt. Endet dort ein Download, duerfen alle wieder,
//! der Termin am Eintrag gilt nur, falls sonst nichts passiert. Lehnt der Server eine Weile nichts
//! mehr ab, lag es an den Dateien: Dann fragen nur noch die abgelehnten nacheinander, zuletzt.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use velo_engine::reqwest::Url;
use velo_store::{DownloadRow, State};

use crate::{BUSY, Error, Manager, unix_seconds};

/// Nach so vielen Ablehnungen in Folge fragt nur noch alle `PAUSE` Sekunden einer.
const FULL: u32 = 2;
const PAUSE: i64 = 5;
/// So lange gilt ein Server nach einer Ablehnung als voll. Laenger als `PAUSE`: Ist er es wirklich,
/// lehnt er bis dahin wieder jemanden ab.
const RECENT: Duration = Duration::from_secs(10);

/// Server, der ablehnte, waehrend Velo dort selbst Plaetze belegte
#[derive(Default)]
pub(crate) struct Crowd {
    /// Der Server selbst, und von wo die Links zu ihm weiterleiten
    names: HashSet<String>,
    /// So viele Downloads von dort waren da schon zu Ende
    left: u64,
    /// Ablehnungen in Folge
    refused: u32,
    /// Bis dahin fragt niemand
    until: i64,
    /// Abgelehnte Eintraege
    waiting: HashSet<i64>,
}

#[derive(Default)]
pub(crate) struct Crowds {
    all: HashMap<String, Crowd>,
    /// Adressen, die auf verschiedene Server weiterleiten: Sie sagen nichts ueber den vollen
    spread: HashSet<String>,
}

impl Crowds {
    /// Der Eintrag hat seine Antwort: Er wartet nicht mehr.
    fn settled(&mut self, id: i64) {
        self.all.values_mut().for_each(|c| c.waiting.retain(|w| *w != id));
    }

    /// Ein Link von `link` fuehrte zu `server`.
    fn leads(&mut self, link: &str, server: &str) {
        let others = self.all.iter_mut().filter(|(name, _)| *name != server && *name != link);
        if others.filter_map(|(_, c)| c.names.take(link)).count() > 0 {
            self.spread.insert(link.into());
        }
    }
}

pub(crate) fn host(url: &str) -> Option<String> {
    Url::parse(url).ok()?.host_str().map(Into::into)
}

/// Laedt der Eintrag von einem dieser Server? Es zaehlt, wo die Datei zuletzt lag.
pub(crate) fn is_from(row: &DownloadRow, hosts: &HashSet<String>) -> bool {
    !hosts.is_empty() && host(&row.info.final_url).or_else(|| host(&row.url)).is_some_and(|h| hosts.contains(&h))
}

impl Manager {
    /// Der Start ist gescheitert. Lag es an Velos eigenen Downloads, wartet der Eintrag auf sie.
    pub(crate) fn note_crowd(&self, id: i64, url: &str, e: &Error) {
        let mut crowds = self.inner.crowd.lock().unwrap();
        crowds.settled(id);
        let Error::Engine(e) = e else { return };
        let Some(now) = e.crowd() else { return };
        let link = host(url);
        link.iter().for_each(|l| crowds.leads(l, &now.host));
        let link = link.filter(|l| !crowds.spread.contains(l));
        let c = crowds.all.entry(now.host.clone()).or_insert_with(|| Crowd { left: now.left, ..Default::default() });
        c.names.extend([Some(now.host.clone()), link].into_iter().flatten());
        // Endete seit der Anfrage einer, weckt `wake_crowd` auch diesen
        c.left = c.left.min(now.left);
        c.refused += 1;
        if c.refused >= FULL {
            c.until = unix_seconds() + PAUSE;
        }
        c.waiting.insert(id);
    }

    /// Der Server hat den Eintrag angenommen.
    pub(crate) fn has_room(&self, id: i64, url: &str, server: Option<String>) {
        let mut crowds = self.inner.crowd.lock().unwrap();
        crowds.settled(id);
        let Some(server) = server else { return };
        host(url).iter().for_each(|l| crowds.leads(l, &server));
        if let Some(c) = crowds.all.get_mut(&server) {
            (c.refused, c.until) = (0, 0);
        }
    }

    pub(crate) fn forget_crowd(&self, ids: &HashSet<i64>) {
        self.inner.crowd.lock().unwrap().all.values_mut().for_each(|c| c.waiting.retain(|id| !ids.contains(id)));
    }

    /// Server, bei denen gerade keiner mehr durchkommt
    pub(crate) fn full_hosts(&self) -> HashSet<String> {
        let crowds = self.inner.crowd.lock().unwrap();
        crowds.all.values().filter(|c| c.refused >= FULL).flat_map(|c| c.names.iter().cloned()).collect()
    }

    /// Von jedem belegten Server fragt nur einer auf einmal, zuerst wer noch nicht abgelehnt wurde.
    /// Lehnt er laengst nichts mehr ab, gilt das nur noch fuer die Abgelehnten.
    /// `asking` fragen schon, `first` hat der Nutzer von Hand gestartet.
    pub(crate) fn take_turns(&self, rows: &mut Vec<DownloadRow>, asking: &[DownloadRow], first: Option<i64>, now: i64) {
        for (name, c) in self.inner.crowd.lock().unwrap().all.iter() {
            let here = |r: &DownloadRow| is_from(r, &c.names) || c.waiting.contains(&r.id);
            // Wer eben erst durchkam, bekommt zuerst seine Verbindung: Eine Anfrage naehme sie ihm weg
            let free = c.until <= now && !asking.iter().any(here) && !self.inner.engine.is_connecting(name);
            // Sie teilen sich ihre Plaetze in der Schlange neu auf, andere Server merken nichts davon
            let places: Vec<usize> = (0..rows.len()).filter(|i| here(&rows[*i])).collect();
            let mut order: Vec<DownloadRow> = places.iter().map(|i| rows[*i].clone()).collect();
            order.sort_by_key(|r| (Some(r.id) != first, c.waiting.contains(&r.id)));
            let full = self.inner.engine.refused_within(name, RECENT);
            // Wohin eine fremde Adresse fuehrt, zeigt sich erst beim Fragen. Nach einer Ablehnung
            // probiert Velo den letzten: Eher als der naechste fuehrt er zu einem anderen Server.
            let unknown = |r: &&DownloadRow| {
                !c.waiting.contains(&r.id) && r.info.final_url.is_empty() && host(&r.url).is_some_and(|h| h != *name)
            };
            let next = match order.first() {
                Some(r) if Some(r.id) == first => Some(r),
                _ if !free => None,
                _ if !full => order.iter().find(|r| c.waiting.contains(&r.id)),
                next => order.iter().rfind(unknown).filter(|_| c.refused > 0).or(next),
            };
            let next = next.map(|r| r.id);
            places.into_iter().zip(order).for_each(|(i, r)| rows[i] = r);
            rows.retain(|r| Some(r.id) == next || !here(r) || !full && !c.waiting.contains(&r.id));
        }
    }

    /// Endete inzwischen ein Download, duerfen die Wartenden von dort sofort los.
    pub(crate) fn wake_crowd(&self) {
        let mut ids = Vec::new();
        for (host, c) in self.inner.crowd.lock().unwrap().all.iter_mut() {
            let left = self.inner.engine.left(host);
            if left > c.left {
                (c.left, c.refused, c.until) = (left, 0, 0);
                ids.extend(&c.waiting);
            }
        }
        if ids.is_empty() {
            return;
        }
        let st = self.inner.store.lock().unwrap();
        for id in ids {
            // Ein anderer Grund oder ein Termin des Nutzers gilt weiter
            if st.get(id).is_ok_and(|r| r.state == State::Queued && r.error.as_deref() == Some(BUSY)) {
                let _ = st.undefer(id);
            }
        }
    }
}
