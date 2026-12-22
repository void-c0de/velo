//! Dateien verschieben und umbenennen, ohne je eine zu verlieren.
//!
//! Vor dem ersten Handgriff steht in der Datenbank, was geschehen soll (`umzug:<id>`). Das Original
//! bleibt, bis der Eintrag auf die neue Datei zeigt. Endet Velo mittendrin, bringt `mend` den
//! Umzug zu Ende oder macht ihn rueckgaengig, bevor der Eintrag wieder startet.

use std::collections::HashSet;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use velo_engine::{ProbeInfo, part_path};
use velo_store::{DownloadRow, Store};

use crate::room::{RESERVE, drive, gigabytes};
use crate::{BUSY, Busy, Error, Inner, Manager, Result, Running, State, all_loaded, finished_key, is_finished, names, path_key, unix_seconds};

const KEY: &str = "umzug:";
const BLOCK: usize = 4 << 20;
const UNREACHABLE: &str = "Das Laufwerk mit der Datei ist nicht erreichbar.";
const MOVING: &str = "Die Datei wird gerade verschoben.";
const IN_USE: &str = "Die Datei wird gerade von einem anderen Programm benutzt.";

fn fail(text: impl Into<String>) -> Error {
    Error::Move(text.into())
}

fn cancelled() -> Error {
    fail("Abgebrochen")
}

fn key(id: i64) -> String {
    format!("{KEY}{id}")
}

/// Welche Datei umzieht
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Kind {
    /// Noch nichts Brauchbares geladen: Nur das Ziel aendert sich
    Empty,
    /// Teildatei
    Part,
    /// Fertige Datei (oder ein Stand aus 0.3.2, der direkt am Ziel liegt)
    Whole,
}

/// Vermerk eines laufenden Umzugs.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Journal {
    from: PathBuf,
    to: PathBuf,
    kind: Kind,
    len: u64,
    /// Aenderungszeit des Originals. Nur was noch genau so aussieht, wird spaeter geloescht.
    time: Option<u64>,
    /// Statt umzubenennen wurde kopiert: Das Original loescht Velo erst nach dem Umschreiben des Eintrags
    #[serde(default)]
    copied: bool,
    /// Gescheitert, nur am Ziel liegt noch etwas zum Aufraeumen. Der Eintrag bleibt, wo er ist.
    #[serde(default)]
    given_up: bool,
}

impl Journal {
    fn source(&self) -> PathBuf {
        if self.kind == Kind::Part { part_path(&self.from) } else { self.from.clone() }
    }

    fn target(&self) -> PathBuf {
        if self.kind == Kind::Part { part_path(&self.to) } else { self.to.clone() }
    }

    fn is_original(&self, m: &Metadata) -> bool {
        m.len() == self.len && time_of(m) == self.time
    }
}

fn time_of(m: &Metadata) -> Option<u64> {
    m.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_nanos() as u64)
}

/// Ein Umzug, auch einer, der noch wartet.
#[derive(Default)]
pub(crate) struct Move {
    cancel: AtomicBool,
    /// Der Eintrag ist angehalten, seine Dateien sind in Arbeit
    active: AtomicBool,
    done: AtomicU64,
    total: AtomicU64,
}

impl Move {
    fn check(&self) -> Result<()> {
        if self.cancel.load(SeqCst) { Err(cancelled()) } else { Ok(()) }
    }

    async fn cancelled(&self) {
        while !self.cancel.load(SeqCst) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// Anmeldung eines Umzugs, endet mit ihm.
struct Ticket {
    inner: Arc<Inner>,
    id: i64,
    job: Arc<Move>,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.inner.moves.lock().unwrap().remove(&self.id);
    }
}

/// Stand eines Umzugs fuer die Oberflaeche. Ohne `active` wartet er noch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MoveView {
    pub id: i64,
    pub done: u64,
    pub total: u64,
    pub active: bool,
}

/// Ergebnis je Eintrag. `path` ist der Ort, an dem er jetzt liegt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Moved {
    pub id: i64,
    pub path: String,
    pub error: Option<String>,
}

enum Dest {
    Folder(PathBuf),
    Name(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mend {
    /// Daten und Eintrag passen zusammen
    Settled,
    /// Wo die Daten liegen, zeigt sich erst mit dem fehlenden Laufwerk
    Away,
}

/// Nur wer diese Marke hat, fasst einen vermerkten Umzug an.
struct Hands {
    inner: Arc<Inner>,
    id: i64,
}

impl Drop for Hands {
    fn drop(&mut self) {
        self.inner.mending.lock().unwrap().remove(&self.id);
    }
}

type Step = Arc<dyn Fn(&str) + Send + Sync>;

/// Nur fuer Tests: erzwingt das Kopieren und meldet jeden Schritt.
#[derive(Clone, Default)]
pub(crate) struct Probe {
    copy: bool,
    step: Option<Step>,
}

/// `None` nur, wenn die Datei sicher fehlt. Ohne ihr Laufwerk laesst sich nichts sagen.
fn look(path: &Path) -> Result<Option<Metadata>> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => Ok(Some(m)),
        Ok(_) => Err(fail("Dort liegt ein Ordner mit diesem Namen.")),
        Err(e) if e.kind() == ErrorKind::NotFound && path.ancestors().last().is_some_and(Path::is_dir) => Ok(None),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Err(e.into()),
        Err(_) => Err(fail(UNREACHABLE)),
    }
}

/// `true`: Die Datei ist danach sicher weg.
fn remove(path: &Path) -> bool {
    let _ = patient(None, || std::fs::remove_file(path));
    matches!(look(path), Ok(None))
}

/// Entfernt einen Platzhalter. Alles mit Inhalt bleibt liegen.
fn remove_empty(path: &Path) -> bool {
    match look(path) {
        Ok(Some(m)) if m.len() == 0 => remove(path),
        Ok(_) => true,
        Err(_) => false,
    }
}

/// Virenscanner halten Dateien gern kurz fest, darum mehrere Versuche.
fn patient<T>(job: Option<&Move>, mut work: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..20 {
        match work() {
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::CrossesDevices | ErrorKind::StorageFull) => return Err(e),
            Err(e) if job.is_some_and(|j| j.cancel.load(SeqCst)) => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
            r => return r,
        }
    }
    work()
}

/// Oeffnet das Original so, dass es waehrend des Kopierens niemand sonst benutzt. Haelt es ein
/// anderes Programm offen, scheitert das schon hier.
fn open_source(path: &Path, job: &Move) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const READ_AND_DELETE: u32 = 0x8000_0000 | 0x0001_0000;
        o.access_mode(READ_AND_DELETE).share_mode(0);
    }
    patient(Some(job), || o.open(path))
}

/// Nie etwas ueberschreiben, das inzwischen am Ziel entstanden ist. `len`: was dort liegen darf
fn still_free(p: &Path, len: Option<u64>) -> Result<()> {
    if look(p)?.map(|m| m.len()) == len {
        Ok(())
    } else {
        Err(fail("Am Ziel ist inzwischen eine andere Datei entstanden."))
    }
}

/// Geladene Bereiche als Gegenstueck zu den fehlenden.
fn loaded(len: u64, missing: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let (mut pos, mut out) = (0, Vec::new());
    for &(a, b) in missing {
        if a > pos {
            out.push((pos, a.min(len)));
        }
        pos = pos.max(b);
    }
    if pos < len {
        out.push((pos, len));
    }
    out
}

fn explain(e: io::Error) -> Error {
    match e.kind() {
        ErrorKind::PermissionDenied | ErrorKind::ResourceBusy => fail(IN_USE),
        // ERROR_SHARING_VIOLATION
        _ if cfg!(windows) && e.raw_os_error() == Some(32) => fail(IN_USE),
        ErrorKind::StorageFull => fail("Der Zieldatenträger ist voll."),
        _ => e.into(),
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let clean = |p: &Path| path_key(&p.components().collect::<PathBuf>());
    clean(a) == clean(b) || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Ziele, fuer die ein Umzug vermerkt ist.
pub(crate) fn journal_targets(st: &Store) -> velo_store::Result<HashSet<String>> {
    let all = st.kv_prefix(KEY)?;
    Ok(all.iter().filter_map(|(_, v)| serde_json::from_str::<Journal>(v).ok()).map(|j| path_key(&j.to)).collect())
}

/// Eintraege mit einem Umzug, der nicht zu Ende kam.
pub(crate) fn interrupted(st: &Store) -> velo_store::Result<HashSet<i64>> {
    Ok(st.kv_prefix(KEY)?.iter().filter_map(|(k, _)| k.strip_prefix(KEY)?.parse().ok()).collect())
}

/// Der Eintrag zeigt auf die neue Datei, und sein Vermerk „fertig“ zieht mit.
fn commit(st: &Store, row: &DownloadRow, to: &Path, info: &ProbeInfo) -> velo_store::Result<()> {
    st.durable(|st| {
        let (old, new) = (finished_key(&row.path), finished_key(to));
        st.set_path_and_info(row.id, to, info)?;
        if old == new {
            return Ok(());
        }
        // Was unter diesem Namen einmal fertig wurde, ist laengst nicht mehr da
        st.delete_kv(&new)?;
        if row.state == State::Done
            && let Some(v) = st.get_kv(&old)?
        {
            st.set_kv(&new, &v)?;
            st.delete_kv(&old)?;
        }
        Ok(())
    })
}

impl Manager {
    /// Erzwingt das Kopieren wie auf ein anderes Laufwerk. `step` laeuft bei jedem Schritt (nur Tests).
    #[doc(hidden)]
    pub fn set_move_probe(&self, copy: bool, step: impl Fn(&str) + Send + Sync + 'static) {
        *self.inner.probe.lock().unwrap() = Probe { copy, step: Some(Arc::new(step)) };
    }

    fn step(&self, name: &str) {
        let step = self.inner.probe.lock().unwrap().step.clone();
        if let Some(f) = step {
            f(name);
        }
    }

    /// Verschiebt die Eintraege der Reihe nach in einen vorhandenen Ordner und antwortet, wenn alle
    /// durch sind. Wer noch wartet, laedt solange weiter.
    pub async fn move_items(&self, ids: &[i64], dir: &Path) -> Vec<Moved> {
        let mut ids = ids.to_vec();
        ids.sort_by_cached_key(|id| self.get(*id).map_or((i64::MAX, *id), |i| (i.position, *id)));
        ids.dedup();
        let tickets: Vec<_> = ids.iter().map(|&id| (id, self.ticket(id))).collect();
        let (me, dir) = (self.clone(), dir.to_path_buf());
        // Eigener Task: Wer die Antwort nicht abwartet, bricht nichts ab
        let work = tokio::spawn(async move {
            let mut out = Vec::new();
            for (id, ticket) in tickets {
                let r = match &ticket {
                    Ok(t) => tokio::select! {
                        biased;
                        _ = t.job.cancelled() => Err(cancelled()),
                        turn = me.inner.turn.lock() => {
                            let r = me.relocate(t, Dest::Folder(dir.clone())).await;
                            drop(turn);
                            r
                        }
                    },
                    Err(e) => Err(fail(e.to_string())),
                };
                drop(ticket);
                out.push(me.moved(id, r));
                me.launch(unix_seconds());
            }
            out
        });
        work.await.unwrap_or_default()
    }

    /// Neuer Name im selben Ordner. Liefert den neuen Pfad.
    pub async fn rename_item(&self, id: i64, name: &str) -> Result<String> {
        if name.contains(['/', '\\']) {
            return Err(fail("Der Name darf keine Schrägstriche enthalten."));
        }
        let name = velo_engine::filename::sanitize(name.trim());
        if name.is_empty() {
            return Err(fail("Bitte einen Namen angeben."));
        }
        self.get(id)?;
        let (me, ticket) = (self.clone(), self.ticket(id)?);
        let work = tokio::spawn(async move { me.relocate(&ticket, Dest::Name(name)).await });
        let path = work.await.map_err(io::Error::other)?;
        self.launch(unix_seconds());
        Ok(path?.to_string_lossy().into_owned())
    }

    /// Bricht laufende und wartende Umzuege ab. Das Original bleibt dann, wo es war.
    pub fn cancel_move(&self, ids: &[i64]) {
        let moves = self.inner.moves.lock().unwrap();
        for m in ids.iter().filter_map(|id| moves.get(id)) {
            m.cancel.store(true, SeqCst);
        }
    }

    pub fn moves(&self) -> Vec<MoveView> {
        let moves = self.inner.moves.lock().unwrap();
        let view = |(&id, m): (&i64, &Arc<Move>)| MoveView {
            id,
            done: m.done.load(SeqCst),
            total: m.total.load(SeqCst),
            active: m.active.load(SeqCst),
        };
        let mut all: Vec<MoveView> = moves.iter().map(view).collect();
        all.sort_by_key(|m| m.id);
        all
    }

    /// Sind die Dateien dieses Eintrags gerade unterwegs?
    pub fn is_moving(&self, id: i64) -> bool {
        self.inner.moves.lock().unwrap().get(&id).is_some_and(|m| m.active.load(SeqCst))
    }

    /// Fehler, solange fuer einen der Eintraege ein Umzug laeuft oder ansteht.
    pub fn not_moving(&self, ids: &[i64]) -> Result<()> {
        let moves = self.inner.moves.lock().unwrap();
        if ids.iter().any(|id| moves.contains_key(id)) { Err(fail(MOVING)) } else { Ok(()) }
    }

    /// Fertige Eintraege, deren Datei sicher fehlt. Nicht erreichbare Laufwerke zaehlen nicht.
    /// Fragt Laufwerke ab: nur abseits des Fensters aufrufen.
    pub fn missing_files(&self) -> Result<Vec<i64>> {
        let mut rows = self.inner.store.lock().unwrap().list()?;
        rows.retain(|r| r.state == State::Done);
        let mut gone: Vec<DownloadRow> = rows.into_iter().filter(|r| matches!(look(&r.path), Ok(None))).collect();
        // Gerade umgezogen oder noch nicht zugeordnet: kein Verlust
        let still_there = |r: &DownloadRow| self.get(r.id).is_ok_and(|i| i.state == State::Done && Path::new(&i.path) == r.path);
        gone.retain(|r| {
            self.not_moving(&[r.id]).is_ok() && !self.inner.away.lock().unwrap().contains(&r.id) && still_there(r)
        });
        Ok(gone.iter().map(|r| r.id).collect())
    }

    /// Fertig, aber die Datei ist sicher nicht mehr da. Fragt das Laufwerk ab.
    pub(crate) fn is_gone(&self, row: &DownloadRow) -> bool {
        let known = self.not_moving(&[row.id]).is_ok() && !self.inner.away.lock().unwrap().contains(&row.id);
        known && matches!(look(&row.path), Ok(None))
    }

    fn ticket(&self, id: i64) -> Result<Ticket> {
        let job = Arc::new(Move::default());
        let mut moves = self.inner.moves.lock().unwrap();
        if moves.contains_key(&id) {
            return Err(fail(MOVING));
        }
        moves.insert(id, job.clone());
        Ok(Ticket { inner: self.inner.clone(), id, job })
    }

    fn moved(&self, id: i64, r: Result<PathBuf>) -> Moved {
        match r {
            Ok(p) => Moved { id, path: p.to_string_lossy().into_owned(), error: None },
            Err(e) => Moved { id, path: self.get(id).map(|i| i.path).unwrap_or_default(), error: Some(e.to_string()) },
        }
    }

    /// Bricht Umzuege ab und wartet, bis ihre Dateien wieder frei sind. Aufrufer halten das
    /// Queue-Lock: Ohne das beginnt kein neuer, und wer darauf wartet, laesst sich abbrechen.
    pub(crate) async fn end_moves(&self, ids: &[i64]) {
        self.cancel_move(ids);
        while ids.iter().any(|id| self.is_moving(*id)) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Vor dem Entfernen: Umzuege abbrechen und klaeren, wo die Dateien liegen. Auf ein fehlendes
    /// Laufwerk wartet das nicht, dann bleibt dort eben etwas liegen.
    pub(crate) async fn settle_files(&self, ids: &[i64]) {
        self.end_moves(ids).await;
        let _ = self.mend_items(ids).await;
    }

    /// Nimmt den Eintrag aus dem Betrieb, ohne ihn zu pausieren, und haelt ihn in `busy`.
    async fn hold(&self, t: &Ticket) -> Result<(Option<Running>, Busy)> {
        loop {
            t.job.check()?;
            {
                let mut starting = self.inner.starting.lock().unwrap();
                let mut running = self.inner.running.lock().unwrap();
                if let Some(run) = running.get(&t.id)
                    && run.dl.checkpoint_parts().is_none()
                    && !all_loaded(&run.dl.progress_with(false))
                {
                    return Err(fail("Der Server kann nicht fortsetzen. Das geht erst, wenn der Download fertig ist."));
                }
                self.inner.store.lock().unwrap().get(t.id)?;
                // Ein Start arbeitet mit einer Kopie des alten Pfads
                if let Some((_, h)) = starting.remove(&t.id) {
                    h.abort();
                }
                if let Some((run, busy)) = self.take_off(&mut running, t.id) {
                    t.job.active.store(true, SeqCst);
                    return Ok((Some(run), busy));
                }
                if !self.inner.busy.lock().unwrap().contains_key(&t.id) {
                    t.job.active.store(true, SeqCst);
                    return Ok((None, self.busy(t.id)));
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn relocate(&self, t: &Ticket, dest: Dest) -> Result<PathBuf> {
        let busy = {
            let _queue = tokio::select! {
                biased;
                _ = t.job.cancelled() => return Err(cancelled()),
                q = self.inner.queue.lock() => q,
            };
            self.save_late()?;
            let (run, busy) = self.hold(t).await?;
            if let Some(run) = run {
                self.settle(t.id, run.dl, Some(State::Queued), None).await?;
            }
            busy
        };
        let (me, id, job) = (self.clone(), t.id, t.job.clone());
        let work = tokio::task::spawn_blocking(move || {
            let _busy = busy;
            me.carry(id, &job, dest)
        });
        let r = work.await.map_err(io::Error::other)?;
        if r.is_ok() {
            // Am neuen Ort ist vielleicht Platz
            self.inner.no_space.lock().unwrap().remove(&t.id);
        }
        r
    }

    /// Der eigentliche Umzug. Blockiert.
    fn carry(&self, id: i64, job: &Move, dest: Dest) -> Result<PathBuf> {
        let _hands = self.hands(id).ok_or_else(|| fail(UNREACHABLE))?;
        if self.mend(id) == Mend::Away {
            return Err(fail(UNREACHABLE));
        }
        let (row, missing, known) = {
            let st = self.inner.store.lock().unwrap();
            let row = st.get(id)?;
            let own = path_key(&row.path);
            if st.paths()?.iter().filter(|(p, _)| path_key(p) == own).count() > 1 {
                return Err(fail("Mehrere Einträge benutzen diese Datei."));
            }
            let known = st.get_kv(&finished_key(&row.path))?;
            (row, st.load_checkpoint(id)?, known)
        };
        let from = row.path.clone();
        let (kind, meta) = inspect(&row, missing.is_some())?;
        let size = row.info.size.unwrap_or(row.done_bytes);
        if row.state == State::Done
            && let Some(k) = &known
            && k.split('\n').next() == Some(size.to_string().as_str())
            && !is_finished(k, size, &row.info)
        {
            return Err(fail("Dort liegt inzwischen eine andere Datei."));
        }
        let old_name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let old_dir = from.parent().unwrap_or(Path::new("")).to_path_buf();
        let mut info = row.info.clone();
        let (dir, name, exact) = match dest {
            Dest::Folder(dir) => {
                if !dir.is_absolute() || !dir.is_dir() {
                    return Err(fail(format!("Ordner nicht gefunden: {}", dir.display())));
                }
                if same_dir(&dir, &old_dir) {
                    return Ok(from);
                }
                // 7-Zip findet die Teile nur unter ihrem Namen
                let part = velo_links::part_number(&old_name).is_some();
                (dir, old_name, part)
            }
            Dest::Name(name) => {
                if name == old_name {
                    return Ok(from);
                }
                // Vorlaeufiger Name: Sonst gewinnt beim Start wieder der des Servers
                if info.final_url.is_empty() && info.filename.is_empty() {
                    info.filename = name.clone();
                }
                (old_dir, name, true)
            }
        };
        if path_key(&dir.join(&name)) == path_key(&from) {
            return self.recase(&row, &dir.join(&name), &info);
        }
        let to = self.claim_target(&dir, &name, exact)?;
        let mut j = Journal {
            from,
            to,
            kind,
            len: meta.as_ref().map_or(0, Metadata::len),
            time: meta.as_ref().and_then(time_of),
            copied: false,
            given_up: false,
        };
        if let Err(e) = self.note_move(id, &j) {
            remove_empty(&j.to);
            return Err(e);
        }
        // Stuerzt ab hier etwas ab, startet der Eintrag erst wieder, wenn `mend` nachgesehen hat
        self.inner.away.lock().unwrap().insert(id);
        self.step("vermerkt");
        let parts = match kind {
            Kind::Part => loaded(j.len, &missing.unwrap_or_default()),
            _ => vec![(0, j.len)],
        };
        if let Err(e) = job.check().and_then(|()| self.transfer(id, &mut j, &parts, job)) {
            // Geht auch das schief, bleibt der Eintrag angehalten, bis `mend` nachgesehen hat
            let _ = self.undo(id, &j);
            return Err(e);
        }
        self.step("umgezogen");
        let saved = commit(&self.inner.store.lock().unwrap(), &row, &j.to, &info);
        if let Err(e) = saved {
            // Das Original ist noch da (Kopie) oder kommt zurueck
            let back = kind == Kind::Empty
                || match look(&j.source()) {
                    Ok(Some(_)) => remove(&j.target()),
                    Ok(None) => patient(None, || std::fs::rename(j.target(), j.source())).is_ok(),
                    Err(_) => false,
                };
            if back {
                let _ = self.undo(id, &j);
            }
            return Err(e.into());
        }
        self.step("gespeichert");
        if row.state == State::Done
            && let Ok(f) = OpenOptions::new().write(true).open(&j.to)
        {
            // Bis 0.5.3 blieben fertige Dateien markiert
            velo_engine::unmark_sparse(&f);
        }
        self.finish_move(id, &j, row.state != State::Done);
        self.drop_empty_dir(&j.from);
        Ok(j.to)
    }

    fn note_move(&self, id: i64, j: &Journal) -> Result<()> {
        let json = serde_json::to_string(j).map_err(io::Error::other)?;
        Ok(self.inner.store.lock().unwrap().durable(|st| st.set_kv(&key(id), &json))?)
    }

    /// Nur Gross- und Kleinschreibung: Fuer Windows ist das dieselbe Datei, es gibt kein zweites Ziel.
    fn recase(&self, row: &DownloadRow, to: &Path, info: &ProbeInfo) -> Result<PathBuf> {
        for (a, b) in [(part_path(&row.path), part_path(to)), (row.path.clone(), to.to_path_buf())] {
            if look(&a)?.is_some() {
                if cfg!(not(windows)) {
                    still_free(&b, None)?;
                }
                patient(None, || std::fs::rename(&a, &b)).map_err(explain)?;
            }
        }
        commit(&self.inner.store.lock().unwrap(), row, to, info)?;
        Ok(to.into())
    }

    /// Belegt einen freien Namen. Auch die Teildatei daneben muss frei sein, und kein Eintrag darf
    /// schon dorthin zeigen: Sonst waere nach einem Absturz offen, wem die Datei gehoert.
    fn claim_target(&self, dir: &Path, name: &str, exact: bool) -> Result<PathBuf> {
        let taken = {
            let st = self.inner.store.lock().unwrap();
            let mut taken = journal_targets(&st)?;
            taken.extend(st.paths()?.iter().map(|(p, _)| path_key(p)));
            taken
        };
        for p in names(dir, name).take(if exact { 1 } else { usize::MAX }) {
            if taken.contains(&path_key(&p)) || std::fs::symlink_metadata(part_path(&p)).is_ok() {
                continue;
            }
            match OpenOptions::new().write(true).create_new(true).open(&p) {
                Ok(_) => return Ok(p),
                Err(_) if std::fs::symlink_metadata(&p).is_ok() => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(fail(format!("„{name}“ liegt dort schon.")))
    }

    /// Bringt die Daten ans Ziel. Scheitert es, ist das Original unberuehrt. `j.copied`: Am Ziel
    /// liegt danach eine eigene, vielleicht halbe Kopie.
    fn transfer(&self, id: i64, j: &mut Journal, parts: &[(u64, u64)], job: &Move) -> Result<()> {
        if j.kind == Kind::Empty {
            return Ok(());
        }
        let (src, dst) = (j.source(), j.target());
        let placeholder = (j.kind == Kind::Whole).then_some(0);
        still_free(&dst, placeholder)?;
        if !self.inner.probe.lock().unwrap().copy {
            match patient(Some(job), || std::fs::rename(&src, &dst)) {
                Err(e) if e.kind() == ErrorKind::CrossesDevices => {}
                r => return r.map_err(explain),
            }
        }
        let total: u64 = parts.iter().map(|(a, b)| b - a).sum();
        job.total.store(total, SeqCst);
        let need = total + self.claim_space(id, &j.to, total) + RESERVE;
        if let Some(room) = self.free_space(&j.to).filter(|room| *room < need) {
            let (drive, missing) = (drive(&j.to), gigabytes(need - room));
            return Err(fail(format!("Zu wenig Platz auf {drive}. Es fehlen {missing:.1} GB.")));
        }
        // Vor dem Oeffnen, danach kommt niemand mehr an die Datei
        let zone = velo_engine::zone::read(&src);
        let input = open_source(&src, job).map_err(explain)?;
        let before = input.metadata()?;
        if !j.is_original(&before) {
            return Err(fail("Die Datei hat sich gerade geändert."));
        }
        let copy = part_path(&j.to);
        still_free(&copy, None)?;
        // Vor dem ersten Byte: Eine halbe Kopie hat schon die volle Laenge
        j.copied = true;
        self.note_move(id, j)?;
        let out = match OpenOptions::new().read(true).write(true).create_new(true).open(&copy) {
            Ok(f) => f,
            Err(e) => {
                j.copied = false;
                return Err(explain(e));
            }
        };
        if j.kind == Kind::Part {
            velo_engine::mark_sparse(&out);
        }
        out.set_len(j.len).map_err(explain)?;
        let mut buf = vec![0u8; BLOCK];
        for &(a, b) in parts {
            let mut pos = a;
            while pos < b {
                self.step("block");
                job.check()?;
                let n = ((b - pos) as usize).min(BLOCK);
                read_at(&input, &mut buf[..n], pos)?;
                write_at(&out, &buf[..n], pos).map_err(explain)?;
                pos += n as u64;
                let done = job.done.fetch_add(n as u64, SeqCst) + n as u64;
                self.inner.busy.lock().unwrap().insert(id, Some((j.to.clone(), total - done)));
            }
        }
        if let Some(mark) = zone {
            velo_engine::zone::write(&copy, &mark);
        }
        if let Ok(t) = before.modified() {
            let _ = out.set_modified(t);
        }
        out.sync_all().map_err(explain)?;
        if out.metadata()?.len() != j.len {
            return Err(fail("Die Kopie ist unvollständig."));
        }
        drop(out);
        job.check()?;
        if j.kind == Kind::Whole {
            // Erst die vollstaendige Kopie bekommt den richtigen Namen
            still_free(&dst, placeholder)?;
            patient(Some(job), || std::fs::rename(&copy, &dst)).map_err(explain)?;
        }
        Ok(())
    }

    /// Raeumt nach einem Fehlschlag am Ziel auf. Geht das gerade nicht, holt es `mend` nach. Dann
    /// steht im Vermerk, dass der Umzug aufgegeben ist: Was liegen blieb, wird nie zur Datei.
    fn undo(&self, id: i64, j: &Journal) -> Result<()> {
        let copy = !j.copied || remove(&part_path(&j.to));
        if remove_empty(&j.to) && copy {
            self.inner.store.lock().unwrap().delete_kv(&key(id))?;
        } else if !j.given_up {
            self.note_move(id, &Journal { given_up: true, ..j.clone() })?;
        }
        self.inner.away.lock().unwrap().remove(&id);
        Ok(())
    }

    /// Der Eintrag zeigt auf das Ziel: Reste am alten Ort entfernen. Bleibt etwas liegen, versucht es
    /// der naechste Start noch einmal.
    fn finish_move(&self, id: i64, j: &Journal, unfinished: bool) {
        let mut clean = true;
        if j.kind != Kind::Empty {
            clean = match look(&j.source()) {
                // Verschwand das neue Laufwerk gerade, bleibt das Original
                Ok(Some(m)) if j.is_original(&m) => matches!(look(&j.target()), Ok(Some(_))) && remove(&j.source()),
                r => r.is_ok(),
            };
        }
        if unfinished {
            clean &= remove_empty(&j.from);
            if j.kind == Kind::Empty {
                // Ohne gespeicherten Stand faengt der Download sowieso von vorn an
                let _ = std::fs::remove_file(part_path(&j.from));
            }
        }
        if clean {
            let _ = self.inner.store.lock().unwrap().delete_kv(&key(id));
        }
        self.inner.away.lock().unwrap().remove(&id);
    }

    /// Leer gewordene Paketordner verschwinden, aber nur unterhalb von Velos eigenem Ordner.
    fn drop_empty_dir(&self, file: &Path) {
        let own = PathBuf::from(path_key(&self.settings().download_dir));
        if let Some(dir) = file.parent() {
            let key = PathBuf::from(path_key(dir));
            if key != own && key.starts_with(&own) {
                let _ = std::fs::remove_dir(dir); // gelingt nur, wenn er leer ist
            }
        }
    }

    /// `None`: Jemand anderes haengt schon laenger daran, etwa an einem traegen Laufwerk. Blockiert.
    fn hands(&self, id: i64) -> Option<Hands> {
        for _ in 0..200 {
            if self.inner.mending.lock().unwrap().insert(id) {
                return Some(Hands { inner: self.inner.clone(), id });
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }

    /// Bringt einen unterbrochenen Umzug zu Ende oder macht ihn rueckgaengig. Blockiert. Aufrufer
    /// halten `Hands`.
    fn mend(&self, id: i64) -> Mend {
        let r = self.mend_one(id).unwrap_or(Mend::Away);
        if r == Mend::Settled {
            self.inner.away.lock().unwrap().remove(&id);
        }
        r
    }

    fn mend_one(&self, id: i64) -> Result<Mend> {
        let found = {
            let st = self.inner.store.lock().unwrap();
            let Some(json) = st.get_kv(&key(id))? else { return Ok(Mend::Settled) };
            match (serde_json::from_str::<Journal>(&json), st.get(id)) {
                (Ok(j), Ok(row)) => Some((j, row, st.paths()?)),
                _ => None,
            }
        };
        let forget = || -> Result<Mend> {
            self.inner.store.lock().unwrap().delete_kv(&key(id))?;
            Ok(Mend::Settled)
        };
        let Some((j, row, paths)) = found else { return forget() };
        let uses = |p: &Path| paths.iter().filter(|(q, _)| path_key(q) == path_key(p)).count();
        if j.given_up {
            if uses(&j.to) > 0 {
                return forget();
            }
            self.undo(id, &j)?;
            return Ok(Mend::Settled);
        }
        let unfinished = row.state != State::Done;
        let save = |to: &Path| commit(&self.inner.store.lock().unwrap(), &row, to, &row.info);
        let (source, target) = (look(&j.source()), look(&j.target()));

        if path_key(&row.path) == path_key(&j.to) {
            if uses(&j.from) > 0 || uses(&j.to) > 1 {
                return forget();
            }
            // Stromausfall: Die Datenbank ist weiter als das Laufwerk
            let nothing = |m: &Option<Metadata>| m.as_ref().is_none_or(|m| m.len() == 0);
            let lost = j.len > 0 && j.kind != Kind::Empty && target.as_ref().is_ok_and(nothing) && look(&j.to).as_ref().is_ok_and(nothing);
            match source {
                Ok(Some(m)) if lost && j.is_original(&m) => {
                    save(&j.from)?;
                    self.undo(id, &j)?;
                }
                Err(_) if lost => return Ok(Mend::Away),
                // Das Original ist gerade die einzige erreichbare Datei
                Ok(Some(_)) if target.is_err() && j.kind != Kind::Empty => return Ok(Mend::Away),
                _ => self.finish_move(id, &j, unfinished),
            }
            return Ok(Mend::Settled);
        }
        if path_key(&row.path) != path_key(&j.from) || uses(&j.from) != 1 || uses(&j.to) > 0 {
            return forget();
        }
        let complete = |m: &Metadata| m.len() == j.len;
        match (source, target) {
            _ if j.kind == Kind::Empty => self.undo(id, &j)?,
            // Teildateien haben von Anfang an die volle Laenge: Das beweist nichts, das Original gilt
            (Ok(Some(m)), Ok(Some(t))) if j.kind == Kind::Whole && j.len > 0 && complete(&t) && j.is_original(&m) => {
                save(&j.to)?;
                self.finish_move(id, &j, unfinished);
            }
            (Ok(Some(_)), _) => self.undo(id, &j)?,
            // Ohne das Original ist nicht zu sagen, wie weit eine kopierte Teildatei kam
            (Ok(None), Ok(Some(t))) if complete(&t) && !(j.copied && j.kind == Kind::Part) => {
                save(&j.to)?;
                self.finish_move(id, &j, unfinished);
            }
            // Nichts Brauchbares mehr da: Das war nicht Velo
            (Ok(None), Ok(_)) => self.undo(id, &j)?,
            _ => return Ok(Mend::Away),
        }
        Ok(Mend::Settled)
    }

    /// Unterbrochene Umzuege, um die sich gerade niemand kuemmert.
    pub(crate) async fn mend_all(&self) {
        let away: Vec<i64> = self.inner.away.lock().unwrap().iter().copied().collect();
        let ids: Vec<i64> = away.into_iter().filter(|id| self.not_moving(&[*id]).is_ok()).collect();
        if !ids.is_empty() {
            let _ = self.mend_items(&ids).await;
            self.launch(unix_seconds());
        }
    }

    /// Fehler, wenn die Daten eines Eintrags gerade nicht auffindbar sind.
    pub(crate) async fn mend_items(&self, ids: &[i64]) -> Result<()> {
        let mut result = Ok(());
        for &id in ids {
            if !self.inner.away.lock().unwrap().contains(&id) {
                continue;
            }
            let me = self.clone();
            let work = move || {
                let _hands = me.hands(id)?;
                // Inzwischen hat ihn jemand erledigt oder ein neuer Umzug laeuft
                let open = me.inner.away.lock().unwrap().contains(&id) && me.not_moving(&[id]).is_ok();
                Some(if open { me.mend(id) } else { Mend::Settled })
            };
            let away = tokio::task::spawn_blocking(work).await.ok().flatten() != Some(Mend::Settled);
            if away {
                result = Err(fail(UNREACHABLE));
            }
            let st = self.inner.store.lock().unwrap();
            let Ok(row) = st.get(id) else { continue };
            let noted = row.error.as_deref() == Some(UNREACHABLE);
            // Laeuft noch die Wartezeit eines ausgelasteten Servers, bleibt deren Grund stehen
            let waits = row.error.as_deref() == Some(BUSY) && row.retry_at.is_some_and(|at| at > unix_seconds());
            if row.state == State::Queued && noted != away && !waits {
                let _ = st.set_state(id, State::Queued, away.then_some(UNREACHABLE));
            }
        }
        result
    }

    /// Die Eintraege sind entfernt, ihre Nummern werden neu vergeben.
    pub(crate) fn forget_moves(&self, ids: &HashSet<i64>) {
        self.inner.away.lock().unwrap().retain(|id| !ids.contains(id));
        self.inner.no_space.lock().unwrap().retain(|id, _| !ids.contains(id));
    }
}

/// Beim Entfernen: Ein alter Vermerk darf nie auf einen anderen Eintrag wirken.
pub(crate) fn forget(st: &Store, id: i64) -> velo_store::Result<()> {
    st.delete_kv(&key(id))
}

/// Was gehoert zu diesem Eintrag, und darf es umziehen?
fn inspect(row: &DownloadRow, checkpoint: bool) -> Result<(Kind, Option<Metadata>)> {
    if row.state == State::Done {
        let m = look(&row.path)?.ok_or_else(|| fail("Datei nicht mehr da"))?;
        return Ok((Kind::Whole, Some(m)));
    }
    let (target, part) = match (look(&row.path), look(&part_path(&row.path))) {
        (Ok(t), Ok(p)) => (t, p),
        (Err(e), _) | (_, Err(e)) if checkpoint || row.done_bytes > 0 => return Err(e),
        _ => return Ok((Kind::Empty, None)),
    };
    let complete = |m: &Metadata| checkpoint && Some(m.len()) == row.info.size;
    match (target, part) {
        (Some(t), None) if t.len() > 0 && complete(&t) => Ok((Kind::Whole, Some(t))),
        (Some(t), _) if t.len() > 0 => Err(fail("Die alte Datei liegt noch dort, bis die neue fertig ist. Danach geht es.")),
        (_, Some(p)) if complete(&p) => Ok((Kind::Part, Some(p))),
        _ => Ok((Kind::Empty, None)),
    }
}

#[cfg(windows)]
fn read_at(f: &File, mut buf: &mut [u8], mut pos: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_read(buf, pos)?;
        if n == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        buf = &mut buf[n..];
        pos += n as u64;
    }
    Ok(())
}

#[cfg(windows)]
fn write_at(f: &File, mut buf: &[u8], mut pos: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_write(buf, pos)?;
        if n == 0 {
            return Err(ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        pos += n as u64;
    }
    Ok(())
}

#[cfg(unix)]
fn read_at(f: &File, buf: &mut [u8], pos: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, pos)
}

#[cfg(unix)]
fn write_at(f: &File, buf: &[u8], pos: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, buf, pos)
}

#[cfg(test)]
mod tests {
    use super::loaded;

    #[test]
    fn geladen_ist_das_gegenstueck_zum_fehlenden() {
        assert_eq!(loaded(10, &[]), [(0, 10)]);
        assert_eq!(loaded(10, &[(0, 10)]), []);
        assert_eq!(loaded(10, &[(2, 4), (4, 5), (8, 10)]), [(0, 2), (5, 8)]);
        assert_eq!(loaded(0, &[]), []);
    }
}
