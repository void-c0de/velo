//! Nimmt die Datenbank einen Stand gerade nicht an (gesperrt, Platte voll), geht er nicht verloren:
//! Er bleibt im Speicher, bis es klappt. Sonst stuende ein beendeter Download ewig als laufend da.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use velo_store::{DownloadRow, State, Store};

use crate::{Manager, Result, retry_deadline};

const EVERY: Duration = Duration::from_secs(1);

/// Was vom Download schon auf der Platte ist
pub(crate) enum Loaded {
    /// Gespeicherter Stand gilt weiter
    Keep,
    Nothing,
    /// Fehlende Bereiche und geladene Bytes
    Missing(Vec<(u64, u64)>, u64),
}

/// Stand, mit dem ein Download nicht mehr laeuft
pub(crate) struct End {
    pub id: i64,
    pub loaded: Loaded,
    /// `None`: Zustand bleibt, wie er ist
    pub state: Option<(State, Option<String>)>,
    pub retry_at: Option<i64>,
}

#[derive(Default)]
pub(crate) struct Later {
    ends: Vec<End>,
    tried: Option<Instant>,
}

impl Later {
    fn save_all(&mut self, st: &mut Store) -> velo_store::Result<()> {
        while let Some(end) = self.ends.last() {
            let saved = unless_gone(end.save(st));
            // Danach: Der Versuch selbst kann laenger dauern als die Pause
            self.tried = Some(Instant::now());
            saved?;
            self.ends.pop();
        }
        Ok(())
    }
}

impl End {
    pub fn new(id: i64, state: State, error: Option<&str>) -> Self {
        Self { id, loaded: Loaded::Keep, state: Some((state, error.map(Into::into))), retry_at: None }
    }

    /// Wartet noch so viele Sekunden.
    pub fn later(id: i64, seconds: u64, why: Option<&str>) -> Self {
        Self { retry_at: Some(retry_deadline(seconds)), ..Self::new(id, State::Queued, why) }
    }

    /// Was `old` schon wusste und dieser Stand offen laesst
    fn after(mut self, old: End) -> Self {
        if matches!(self.loaded, Loaded::Keep) {
            self.loaded = old.loaded;
        }
        self.state = self.state.or(old.state);
        self.retry_at = self.retry_at.or(old.retry_at);
        self
    }

    fn save(&self, st: &mut Store) -> velo_store::Result<()> {
        match &self.loaded {
            Loaded::Keep => {}
            Loaded::Nothing => st.clear_checkpoint(self.id)?,
            Loaded::Missing(rest, done) => st.save_checkpoint(self.id, rest, *done)?,
        }
        if let Some((state, error)) = &self.state {
            st.set_state(self.id, *state, error.as_deref())?;
        }
        self.retry_at.map_or(Ok(()), |at| st.defer(self.id, at))
    }
}

/// Einen inzwischen entfernten Eintrag gibt es nicht mehr zu speichern.
fn unless_gone(r: velo_store::Result<()>) -> velo_store::Result<()> {
    match r {
        Err(velo_store::Error::NotFound(_)) => Ok(()),
        r => r,
    }
}

impl Manager {
    /// Speichert den Stand, sonst bald noch einmal. Haengt schon einer fest, wartet der naechste nicht.
    pub(crate) fn save_end(&self, st: &mut Store, mut end: End) -> Result<()> {
        let mut later = self.inner.later.lock().unwrap();
        if let Some(i) = later.ends.iter().position(|e| e.id == end.id) {
            end = end.after(later.ends.remove(i));
        }
        let saved = unless_gone(if later.ends.is_empty() { end.save(st) } else { st.without_waiting(|st| end.save(st)) });
        if saved.is_err() {
            later.ends.push(end);
            later.tried = Some(Instant::now());
        }
        Ok(saved?)
    }

    /// Holt nach, was die Datenbank nicht angenommen hat. Jede Handlung, die sich auf den
    /// gespeicherten Zustand verlaesst, ruft das zuerst.
    pub(crate) fn save_late(&self) -> Result<()> {
        // Erst fragen, dann sperren: `store` kommt vor `later`
        if !self.has_unsaved() {
            return Ok(());
        }
        let mut st = self.inner.store.lock().unwrap();
        let mut later = self.inner.later.lock().unwrap();
        Ok(later.save_all(&mut st)?)
    }

    /// Wie `save_late`, aber hoechstens einmal je Sekunde und ohne zu warten: Anzeige und
    /// VPN-Pruefung haengen daran.
    pub(crate) fn save_late_sometimes(&self) {
        let due = {
            let later = self.inner.later.lock().unwrap();
            !later.ends.is_empty() && later.tried.is_none_or(|t| t.elapsed() >= EVERY)
        };
        if !due {
            return;
        }
        let mut st = self.inner.store.lock().unwrap();
        let mut later = self.inner.later.lock().unwrap();
        if let Err(e) = st.without_waiting(|st| later.save_all(st)) {
            eprintln!("Stand laesst sich noch nicht speichern: {e}");
        }
    }

    /// Alle Eintraege, wie sie wirklich stehen: auch mit dem, was noch nicht gespeichert ist.
    pub(crate) fn true_rows(&self, st: &Store) -> Result<Vec<DownloadRow>> {
        let mut rows = st.list()?;
        let later = self.inner.later.lock().unwrap();
        for end in &later.ends {
            let Some(r) = rows.iter_mut().find(|r| r.id == end.id) else { continue };
            if let Some((state, error)) = &end.state {
                (r.state, r.error) = (*state, error.clone());
            }
            match end.loaded {
                Loaded::Keep => {}
                Loaded::Nothing => r.done_bytes = 0,
                Loaded::Missing(_, done) => r.done_bytes = done,
            }
        }
        Ok(rows)
    }

    /// Die Eintraege gibt es nicht mehr, ihre Nummern werden neu vergeben.
    pub(crate) fn forget_unsaved(&self, ids: &HashSet<i64>) {
        self.inner.later.lock().unwrap().ends.retain(|e| !ids.contains(&e.id));
    }

    pub(crate) fn has_unsaved(&self) -> bool {
        !self.inner.later.lock().unwrap().ends.is_empty()
    }
}
