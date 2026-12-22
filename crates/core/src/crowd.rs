//! Belegt Velo die Plaetze eines Servers selbst, fragen die naechsten von dort nacheinander.
//!
//! So belegt ein voller Server hoechstens einen von Velos Plaetzen mit Nachfragen, und er wird
//! nicht mit der ganzen Warteschlange abgefragt. Endet dort ein Download, duerfen alle wieder,
//! der Termin am Eintrag gilt nur, falls sonst nichts passiert. Nimmt der Server mehr Downloads
//! an als bei der letzten Ablehnung, lag es an der Datei: Dann gilt fuer die anderen nichts mehr.

use std::collections::{HashMap, HashSet};

use velo_engine::reqwest::Url;
use velo_store::{DownloadRow, State};

use crate::{BUSY, Error, Manager, unix_seconds};

/// Nach so vielen Ablehnungen in Folge fragt nur noch alle `PAUSE` Sekunden einer.
const FULL: u32 = 2;
const PAUSE: i64 = 5;

/// Server, der ablehnte, waehrend Velo dort selbst Plaetze belegte
#[derive(Default)]
pub(crate) struct Crowd {
    /// Der Server selbst, und von wo die Links zu ihm weiterleiten
    names: HashSet<String>,
    /// So viele Downloads von dort waren da schon zu Ende
    left: u64,
    /// So viele liefen bei der letzten Ablehnung
    others: usize,
    /// Ablehnungen in Folge
    refused: u32,
    /// Bis dahin fragt niemand
    until: i64,
    /// Abgelehnte Eintraege
    waiting: HashSet<i64>,
}

pub(crate) type Crowds = HashMap<String, Crowd>;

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
        crowds.values_mut().for_each(|c| c.waiting.retain(|w| *w != id));
        let Error::Engine(e) = e else { return };
        let Some(now) = e.crowd() else { return };
        let c = crowds.entry(now.host.clone()).or_insert_with(|| Crowd { left: now.left, ..Default::default() });
        c.names.extend([Some(now.host.clone()), host(url)].into_iter().flatten());
        // Endete seit der Anfrage einer, weckt `wake_crowd` auch diesen
        c.left = c.left.min(now.left);
        c.others = now.others;
        c.refused += 1;
        if c.refused >= FULL {
            c.until = unix_seconds() + PAUSE;
        }
        c.waiting.insert(id);
    }

    /// Der Server hat den Eintrag angenommen.
    pub(crate) fn has_room(&self, id: i64, host: Option<String>) {
        let mut crowds = self.inner.crowd.lock().unwrap();
        crowds.values_mut().for_each(|c| c.waiting.retain(|w| *w != id));
        let Some(host) = host else { return };
        let Some(c) = crowds.get_mut(&host) else { return };
        (c.refused, c.until) = (0, 0);
        // Dieser hier zaehlt noch nicht mit
        if self.inner.engine.serving(&host) + 1 > c.others {
            crowds.remove(&host);
        }
    }

    pub(crate) fn forget_crowd(&self, ids: &HashSet<i64>) {
        self.inner.crowd.lock().unwrap().values_mut().for_each(|c| c.waiting.retain(|id| !ids.contains(id)));
    }

    /// Server, bei denen gerade keiner mehr durchkommt
    pub(crate) fn full_hosts(&self) -> HashSet<String> {
        let crowds = self.inner.crowd.lock().unwrap();
        crowds.values().filter(|c| c.refused >= FULL).flat_map(|c| c.names.iter().cloned()).collect()
    }

    /// Von jedem belegten Server fragt nur einer auf einmal, zuerst wer noch nicht abgelehnt wurde.
    /// `asking` fragen schon, `first` hat der Nutzer von Hand gestartet.
    pub(crate) fn take_turns(&self, rows: &mut Vec<DownloadRow>, asking: &[DownloadRow], first: Option<i64>, now: i64) {
        for (host, c) in self.inner.crowd.lock().unwrap().iter() {
            let here = |r: &&DownloadRow| is_from(r, &c.names);
            // Wer eben erst durchkam, bekommt zuerst seine Verbindung: Eine Anfrage naehme sie ihm weg
            let free = c.until <= now && !asking.iter().any(|r| here(&r)) && !self.inner.engine.is_connecting(host);
            let next = rows.iter().filter(here).min_by_key(|r| (Some(r.id) != first, c.waiting.contains(&r.id)));
            let next = next.filter(|r| free || Some(r.id) == first).map(|r| r.id);
            rows.retain(|r| Some(r.id) == next || !is_from(r, &c.names));
        }
    }

    /// Endete inzwischen ein Download, duerfen die Wartenden von dort sofort los.
    pub(crate) fn wake_crowd(&self) {
        let mut ids = Vec::new();
        for (host, c) in self.inner.crowd.lock().unwrap().iter_mut() {
            let left = self.inner.engine.left(host);
            if left > c.left {
                (c.left, c.refused, c.until) = (left, 0, 0);
                ids.extend(c.waiting.drain());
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
