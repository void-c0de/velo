//! Voller Datentraeger: Was nicht passt, wartet, statt zu scheitern. Gerechnet wird pro Laufwerk,
//! und etwas Platz bleibt immer frei, sonst stocken Windows und Velos eigene Datenbank.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;

use velo_engine::ProbeInfo;

use crate::{Error, Manager, Result, Running, State, unix_seconds};

/// Bleibt auf jedem Laufwerk frei.
pub const RESERVE: u64 = 500_000_000;

pub(crate) type FreeSpace = Arc<dyn Fn(&Path) -> Option<u64> + Send + Sync>;

/// Was ein wartender Download noch braucht und wo.
#[derive(Clone, Debug)]
pub(crate) struct Need {
    pub path: PathBuf,
    pub bytes: u64,
}

/// Laufwerk oder Netzwerkfreigabe von `path`
pub fn drive(path: &Path) -> String {
    path.components().next().map(|c| c.as_os_str().to_string_lossy().to_uppercase()).unwrap_or_default()
}

/// Was andere Downloads auf dem Laufwerk von `path` noch belegen werden.
pub(crate) fn pending_on_drive<'a>(path: &Path, others: impl Iterator<Item = (&'a Path, u64)>) -> u64 {
    let own = drive(path);
    others.filter(|(p, _)| drive(p) == own).map(|(_, rest)| rest).sum()
}

/// Laufende Downloads, Starts und Umzuege, jeweils mit ihrem Rest.
fn pending(path: &Path, running: &HashMap<i64, Running>, busy: &HashMap<i64, Option<(PathBuf, u64)>>) -> u64 {
    let loads = running.values().map(|r| {
        let p = r.dl.progress_with(false);
        (r.path.as_path(), p.total.unwrap_or(0).saturating_sub(p.done))
    });
    pending_on_drive(path, loads.chain(busy.values().flatten().map(|(p, n)| (p.as_path(), *n))))
}

/// Aufgerundet, damit nie „0.0“ fehlt
pub(crate) fn gigabytes(bytes: u64) -> f64 {
    (bytes as f64 / 1e8).ceil().max(1.0) / 10.0
}

pub(crate) fn too_full(path: &Path, missing: u64, bytes: u64) -> Error {
    Error::Space { drive: drive(path), missing: gigabytes(missing), bytes }
}

impl Manager {
    /// Ersetzt die Abfrage des freien Platzes (fuer Tests).
    pub fn set_free_space(&self, f: impl Fn(&Path) -> Option<u64> + Send + Sync + 'static) {
        *self.inner.free.lock().unwrap() = Arc::new(f);
    }

    /// Freie Bytes auf dem Laufwerk. Kann bei Netzlaufwerken haengen: nie unter einer Sperre.
    pub fn free_space(&self, path: &Path) -> Option<u64> {
        let free = self.inner.free.lock().unwrap().clone();
        free(path)
    }

    /// So viele GB fehlen, um `bytes` neben den laufenden Downloads abzulegen. `None`: passt oder unbekannt.
    pub fn lacks_space(&self, path: &Path, bytes: u64) -> Option<f64> {
        let others = {
            let running = self.inner.running.lock().unwrap();
            let busy = self.inner.busy.lock().unwrap();
            pending(path, &running, &busy)
        };
        let need = bytes.saturating_add(others).saturating_add(RESERVE);
        let missing = need.saturating_sub(self.free_space(path)?);
        (missing > 0).then(|| gigabytes(missing))
    }

    /// Merkt `own` fuer `id` in `busy` vor und liefert, was die anderen dort noch belegen werden.
    pub(crate) fn claim_space(&self, id: i64, path: &Path, own: u64) -> u64 {
        let running = self.inner.running.lock().unwrap();
        let mut busy = self.inner.busy.lock().unwrap();
        busy.insert(id, None);
        let others = pending(path, &running, &busy);
        busy.insert(id, Some((path.to_path_buf(), own)));
        others
    }

    /// Reicht der Platz? Laufende Downloads und Umzuege belegen ihren Rest erst nach und nach.
    /// Merkt den Platz gleich vor: Gleichzeitige Starts sehen einander.
    pub(crate) fn check_space(&self, id: i64, path: &Path, info: &ProbeInfo, resume: Option<&Vec<(u64, u64)>>) -> Result<()> {
        let Some(size) = info.size else { return Ok(()) };
        let own: u64 = match resume {
            Some(rem) => rem.iter().map(|(a, b)| b - a).sum(),
            // Von vorn: Die Engine leert zuerst die alte Teildatei
            None => size.saturating_sub(velo_engine::disk::allocated(&velo_engine::part_path(path))),
        };
        if own == 0 {
            return Ok(());
        }
        let need = own + self.claim_space(id, path, own) + RESERVE;
        match self.free_space(path) {
            Some(free) if free < need => Err(too_full(path, need - free, own)),
            _ => Ok(()),
        }
    }

    /// Ab jetzt wartet `id` auf Platz.
    pub(crate) fn wait_for_room(&self, id: i64, path: &Path, bytes: u64) {
        self.inner.no_space.lock().unwrap().insert(id, Need { path: path.into(), bytes });
    }

    /// Diese Eintraege warten auf Platz oder auf das Laufwerk mit ihren Daten: nicht starten.
    pub(crate) fn held_back(&self) -> HashSet<i64> {
        let mut ids: HashSet<i64> = self.inner.no_space.lock().unwrap().keys().copied().collect();
        ids.extend(self.inner.away.lock().unwrap().iter());
        ids
    }

    /// Gibt Wartende frei, sobald sie passen, ohne einen Server zu fragen.
    async fn check_room(&self) {
        let waiting = self.inner.no_space.lock().unwrap().clone();
        if waiting.is_empty() {
            return;
        }
        let me = self.clone();
        let paths: HashMap<String, PathBuf> = waiting.values().map(|n| (drive(&n.path), n.path.clone())).collect();
        let free = move || paths.into_iter().map(|(d, p)| (d, me.free_space(&p))).collect::<HashMap<_, _>>();
        let Ok(free) = tokio::task::spawn_blocking(free).await else { return };
        let Ok(mut rows) = self.inner.store.lock().unwrap().list() else { return };
        rows.sort_by_key(|r| (r.position, r.id));
        let mut given: HashMap<String, u64> = HashMap::new();
        let mut any = false;
        for row in rows.iter().filter(|r| r.state == State::Queued) {
            let Some(need) = waiting.get(&row.id) else { continue };
            let others = {
                let running = self.inner.running.lock().unwrap();
                let busy = self.inner.busy.lock().unwrap();
                pending(&need.path, &running, &busy)
            };
            let d = drive(&need.path);
            let given = given.entry(d.clone()).or_default();
            let all = need.bytes + others + *given + RESERVE;
            let text = match free.get(&d).copied().flatten() {
                Some(free) if free < all => Some(too_full(&need.path, all - free, need.bytes).to_string()),
                _ => None,
            };
            let fits = text.is_none();
            if fits {
                *given += need.bytes;
                any = true;
                self.inner.no_space.lock().unwrap().remove(&row.id);
            }
            let st = self.inner.store.lock().unwrap();
            if row.error != text && st.get(row.id).is_ok_and(|r| r.state == State::Queued) {
                let _ = st.set_state(row.id, State::Queued, text.as_deref());
            }
        }
        if any {
            self.launch(unix_seconds());
        }
    }

    /// Sieht nach den Laufwerken: unterbrochene Umzuege zu Ende bringen, Wartende freigeben.
    pub(crate) async fn tend(&self) {
        if self.inner.tending.swap(true, SeqCst) {
            return;
        }
        self.mend_all().await;
        self.check_room().await;
        self.inner.tending.store(false, SeqCst);
    }
}
