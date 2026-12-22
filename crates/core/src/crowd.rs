//! Belegt Velo die Plaetze eines Servers selbst, warten die naechsten Downloads von dort.
//!
//! Endet einer, geht es sofort weiter, der Termin am Eintrag gilt nur, falls sonst nichts
//! passiert. Und lehnt der Server mehrere ab, fragt Velo ihn nicht noch mit dem Rest der
//! Warteschlange.

use std::collections::HashSet;

use velo_engine::reqwest::Url;
use velo_store::{DownloadRow, State};

use crate::{BUSY, EXTRA_RETRY, Error, Manager, unix_seconds};

/// Ab so vielen Abgelehnten gilt der Server als voll. Bei einem liegt es vielleicht nur an der Datei.
const FULL: usize = 2;

pub(crate) struct Waits {
    host: String,
    /// So viele Downloads von dort waren da schon zu Ende
    left: u64,
    /// So lange zaehlt die Ablehnung, `None`: Seither ging dort wieder einer durch
    until: Option<i64>,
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
    pub(crate) fn note_crowd(&self, id: i64, e: &Error) {
        let mut crowd = self.inner.crowd.lock().unwrap();
        match e {
            Error::Engine(e) if let Some(c) = e.crowd() => {
                let until = Some(unix_seconds() + EXTRA_RETRY as i64);
                crowd.insert(id, Waits { host: c.host.clone(), left: c.left, until });
            }
            _ => drop(crowd.remove(&id)),
        }
    }

    /// Der Eintrag laedt: Dort ist also Platz.
    pub(crate) fn has_room(&self, id: i64, host: Option<String>) {
        let mut crowd = self.inner.crowd.lock().unwrap();
        crowd.remove(&id);
        crowd.values_mut().filter(|w| Some(&w.host) == host.as_ref()).for_each(|w| w.until = None);
    }

    /// Server, bei denen gerade keiner mehr durchkommt
    pub(crate) fn full_hosts(&self, now: i64) -> HashSet<String> {
        let crowd = self.inner.crowd.lock().unwrap();
        let refused: Vec<&String> = crowd.values().filter(|w| w.until.is_some_and(|t| t > now)).map(|w| &w.host).collect();
        refused.iter().filter(|h| refused.iter().filter(|o| o == h).count() >= FULL).map(|h| h.to_string()).collect()
    }

    /// Endete inzwischen ein Download, duerfen die Wartenden von dort sofort los.
    pub(crate) fn wake_crowd(&self) {
        let ids: Vec<i64> = {
            let mut crowd = self.inner.crowd.lock().unwrap();
            let woken = |w: &Waits| self.inner.engine.left(&w.host) > w.left;
            let ids = crowd.iter().filter(|(_, w)| woken(w)).map(|(id, _)| *id).collect();
            crowd.retain(|_, w| !woken(w));
            ids
        };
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
