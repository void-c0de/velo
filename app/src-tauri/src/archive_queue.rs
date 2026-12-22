//! Entpacken im Hintergrund, ein Archiv nach dem anderen. Die Oberflaeche zeigt nur an und schickt
//! Befehle. Offene Auftraege ueberleben einen Neustart, Passwoerter nie.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{Emitter as _, State};
use velo_core::{FileMode, Item, Manager, NotRemoved, Removed, State as Stand, Unpack};

use crate::archive::{self, Extracted, Watch};
use crate::archive_cleanup::{self as cleanup, Before, Trash};
use crate::archive_jobs::{self, ArchiveJob, READING};
use crate::waiting::blocking;
use crate::{AppState, Browser, Res, archive_parts as parts, archive_passwords, err, leftovers, logbook};

const KEY: &str = "entpacken-auftraege";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Offered,
    Waiting,
    Running,
    Cleaning,
    Password,
    Problem,
    Done,
}

#[derive(Clone, Debug, PartialEq)]
enum Status {
    /// Als Einziges noch nicht gewollt
    Offered,
    Waiting,
    Running,
    /// Entpackt, die Archivteile kommen gerade weg
    Cleaning,
    Password(Option<String>),
    /// Ohne Text: Mit den Teilen stimmt etwas nicht, das Fenster zeigt es genauer
    Problem(Option<String>),
    Done { folder: PathBuf, note: Option<String> },
}

impl Status {
    fn kind(&self) -> Kind {
        match self {
            Self::Offered => Kind::Offered,
            Self::Waiting => Kind::Waiting,
            Self::Running => Kind::Running,
            Self::Cleaning => Kind::Cleaning,
            Self::Password(_) => Kind::Password,
            Self::Problem(_) => Kind::Problem,
            Self::Done { .. } => Kind::Done,
        }
    }

    fn error(&self) -> Option<String> {
        match self {
            Self::Password(e) | Self::Problem(e) => e.clone(),
            _ => None,
        }
    }

    /// 7-Zip oder das Aufraeumen arbeitet an den Teilen
    fn busy(&self) -> bool {
        matches!(self, Self::Running | Self::Cleaning)
    }
}

/// Ohne `Debug`, damit das Passwort nie in einer Ausgabe landet.
struct Job {
    /// Nur im Speicher. Nummern entfernter Eintraege vergibt die Datenbank neu, diese nie.
    key: u64,
    /// Eintrag von Teil 1. Gilt nur zusammen mit `created_at`.
    id: i64,
    created_at: i64,
    name: String,
    status: Status,
    /// Trotz gemeldeter Probleme entpacken
    force: bool,
    password: Option<String>,
    remember: bool,
    percent: u8,
    cancelled: Arc<AtomicBool>,
    /// Vom Nutzer abgebrochen, nicht nur angehalten
    dropped: bool,
    /// Seit dem Start wurde ein Teil fertig, den dieser Lauf vielleicht nicht kannte
    news: bool,
    /// Eintraege mit den Teilen, solange Velo sie liest
    ids: Vec<i64>,
}

impl Job {
    fn is(&self, item: &Item) -> bool {
        (self.id, self.created_at) == (item.id, item.created_at)
    }
}

/// Was die Oberflaeche sieht
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    key: u64,
    id: i64,
    name: String,
    status: Kind,
    percent: u8,
    error: Option<String>,
    folder: Option<PathBuf>,
    note: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    id: i64,
    created_at: i64,
    name: String,
    status: Kind,
    error: Option<String>,
    force: bool,
}

/// Ein Archiv, das jetzt dran ist
pub struct Task {
    key: u64,
    item: Item,
    items: Vec<Item>,
    force: bool,
    password: Option<String>,
    remember: bool,
    cancelled: Arc<AtomicBool>,
}

#[derive(Debug, PartialEq)]
pub enum End {
    Done(PathBuf),
    /// Entpackt, aufgeraeumt wird noch
    Clean(PathBuf, Before),
    Password,
    Problem(Option<String>),
    /// Abgebrochen oder angehalten
    Stopped,
}

/// Was die Warteschlange braucht. In den Tests ohne 7-Zip.
pub trait Worker: Clone + Send + Sync + 'static {
    fn list(&self) -> Res<Vec<Item>>;
    /// `false`: Einer der Eintraege zieht gerade um.
    fn free(&self, ids: &[i64]) -> bool;
    fn work(&self, task: &Task, watch: Watch) -> End;
    /// Raeumt die Archivteile weg, waehrend schon das naechste Archiv laeuft.
    fn clean(&self, folder: PathBuf, before: Before) -> impl Future<Output = Res<Option<String>>> + Send;
}

/// Stand und Ende eines Eintrags beim letzten Blick auf die Liste. Fehlt er, ist sein Archiv noch offen.
type Seen = (Stand, Option<i64>, i64);

/// Was noch nicht an seinem Platz liegt
#[derive(Default)]
pub struct Coming {
    /// Dateinamen, auf die der Browser noch wartet
    names: Vec<String>,
    /// Eintraege, die umziehen oder darauf warten
    moving: Vec<i64>,
}

#[derive(Default)]
struct Inner {
    jobs: Vec<Job>,
    last_key: u64,
    /// `None`: gerade erst gestartet, Altes bietet Velo nicht an.
    seen: Option<HashMap<i64, Seen>>,
    /// Solange groesser 0, startet nichts.
    held: usize,
}

impl Inner {
    fn job(&mut self, key: u64) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.key == key)
    }

    fn add(&mut self, id: i64, created_at: i64, name: String, status: Status) -> &mut Job {
        self.last_key += 1;
        self.jobs.push(Job {
            key: self.last_key,
            id,
            created_at,
            name,
            status,
            force: false,
            password: None,
            remember: false,
            percent: 0,
            cancelled: Arc::default(),
            dropped: false,
            news: false,
            ids: Vec::new(),
        });
        self.jobs.last_mut().expect("gerade angelegt")
    }
}

/// Zuletzt gesicherter Stand. Aussen `None`: noch unbekannt.
#[derive(Default)]
struct Backup {
    json: Option<Option<String>>,
    error: Option<String>,
}

#[derive(Clone, Default)]
pub struct Queue {
    inner: Arc<Mutex<Inner>>,
    backup: Arc<Mutex<Backup>>,
    /// „Prüfen“ im Fenster laeuft daneben.
    pub window: ArchiveJob,
    /// Teile hinter offenen Seiten stehen noch nicht in der Liste.
    pub browser: Browser,
}

/// Solange es lebt, startet kein Archiv.
pub struct Hold(Queue);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.inner.lock().unwrap().held -= 1;
    }
}

impl Queue {
    pub fn views(&self) -> Vec<View> {
        let view = |j: &Job| {
            let (folder, note) = match &j.status {
                Status::Done { folder, note } => (Some(folder.clone()), note.clone()),
                _ => (None, None),
            };
            let (status, error) = (j.status.kind(), j.status.error());
            View { key: j.key, id: j.id, name: j.name.clone(), status, percent: j.percent, error, folder, note }
        };
        self.inner.lock().unwrap().jobs.iter().map(view).collect()
    }

    /// Offenes fuer den naechsten Start. Laufendes beginnt dann von vorn.
    fn save(&self) -> Option<String> {
        let saved = |j: &Job| {
            let status = match j.status.kind() {
                Kind::Done | Kind::Cleaning => return None,
                Kind::Running if j.dropped => return None,
                Kind::Running => Kind::Waiting,
                other => other,
            };
            Some(Saved { id: j.id, created_at: j.created_at, name: j.name.clone(), status, error: j.status.error(), force: j.force })
        };
        let all: Vec<Saved> = self.inner.lock().unwrap().jobs.iter().filter_map(saved).collect();
        if all.is_empty() { None } else { serde_json::to_string(&all).ok() }
    }

    fn restore(&self, json: &str) {
        let all: Vec<Saved> = serde_json::from_str(json).unwrap_or_default();
        let mut inner = self.inner.lock().unwrap();
        for s in all {
            let status = match s.status {
                Kind::Offered => Status::Offered,
                Kind::Password => Status::Password(s.error),
                Kind::Problem => Status::Problem(s.error),
                _ => Status::Waiting,
            };
            inner.add(s.id, s.created_at, s.name, status).force = s.force;
        }
    }

    pub fn load(&self, mgr: &Manager) {
        let Ok(old) = mgr.note(KEY) else { return };
        if let Some(json) = &old {
            self.restore(json);
        }
        self.backup.lock().unwrap().json = Some(old);
    }

    /// Sichert den Stand, wenn er sich geaendert hat. Blockiert.
    fn store(&self, mgr: &Manager) -> bool {
        // Erst sperren, dann den Stand holen: So gewinnt immer der neueste
        let mut backup = self.backup.lock().unwrap();
        let now = self.save();
        if backup.json.as_ref() == Some(&now) {
            return true;
        }
        match mgr.set_note(KEY, now.as_deref()).map_err(err) {
            Ok(()) => *backup = Backup { json: Some(now), error: None },
            Err(e) if backup.error.as_ref() == Some(&e) => return false,
            Err(e) => {
                logbook::error("Entpacken", format!("Auftraege nicht gesichert: {e}"));
                backup.error = Some(e);
                return false;
            }
        }
        true
    }

    /// Regelmaessig aufrufen. Liefert die Liste. Blockiert.
    pub fn look(&self, mgr: &Manager) -> Res<Vec<Item>> {
        // Vor der Liste fragen: Was dazwischen ankommt, gilt lieber einmal zu lang als unterwegs
        let names = self.browser.lock().unwrap().expected();
        let moving = mgr.moves().iter().map(|m| m.id).collect();
        let items = mgr.list().map_err(err)?;
        self.note(&items, &Coming { names, moving }, mgr.settings().unpack);
        Ok(items)
    }

    /// Bekommt regelmaessig die ganze Liste und findet, was neu fertig ist. Nicht an die
    /// Live-Meldungen gehaengt: Die kommen, bevor die Datenbank den Endstand kennt. Blockiert.
    fn note(&self, items: &[Item], coming: &Coming, unpack: Unpack) {
        let packs = parts::packs(items);
        let expected = parts::by_set(coming.names.iter());
        let moving = parts::by_set(items.iter().filter(|i| coming.moving.contains(&i.id)).map(|i| &i.filename));
        let complete = |p: &&parts::Pack| p.ready().is_some() && !p.lacks(&expected);

        let mut now: HashMap<i64, Seen> = items.iter().map(|i| (i.id, (i.state, i.finished_at, i.created_at))).collect();
        let old = self.inner.lock().unwrap().seen.clone();
        let is_new = |i: &Item| i.state == Stand::Done && old.as_ref().is_none_or(|old| old.get(&i.id) != now.get(&i.id));
        let fresh: Vec<&parts::Pack> = packs.iter().filter(|p| p.items().any(is_new)).collect();
        // Beim Umzug liegen die Teile eine Zeit lang in zwei Ordnern
        let (ready, open): (Vec<_>, Vec<_>) = fresh.into_iter().partition(|p| complete(p) && !p.lacks(&moving));
        // Bis das Archiv bereit ist, bleibt Fertiges neu: Dafuer kann auch ein Umzug sorgen oder dass
        // der Nutzer einen Eintrag entfernt.
        let waiting: HashSet<i64> = open.iter().flat_map(|p| p.items()).filter(|i| is_new(i)).map(|i| i.id).collect();
        now.retain(|id, _| !waiting.contains(id));
        // Der Zielordner kann auf einem traegen Laufwerk liegen: nicht unter der Sperre nachsehen
        let ready: Vec<Item> = ready
            .iter()
            .filter(|_| old.is_some())
            .filter_map(|p| p.ready().cloned())
            .filter(|i| archive::vacant(Path::new(&i.path)).is_ok())
            .collect();
        let whole: HashSet<(i64, i64)> = packs.iter().filter(complete).filter_map(|p| p.ready()).map(|i| (i.id, i.created_at)).collect();
        let entries: HashMap<(i64, i64), &Item> = items.iter().map(|i| ((i.id, i.created_at), i)).collect();

        let mut inner = self.inner.lock().unwrap();
        inner.jobs.retain_mut(|j| {
            let key = (j.id, j.created_at);
            let entry = entries.get(&key);
            if let Some(i) = entry {
                j.name.clone_from(&i.filename);
            }
            match j.status {
                // Kommt ein weiterer Teil dazu, ist das Archiv doch noch nicht fertig. Danach gilt es wieder als neu.
                Status::Offered if !whole.contains(&key) => {
                    now.remove(&j.id);
                    false
                }
                Status::Offered => true,
                Status::Waiting | Status::Password(_) | Status::Problem(_) => entry.is_some(),
                Status::Running | Status::Cleaning | Status::Done { .. } => true,
            }
        });
        inner.seen = Some(now);
        for item in ready {
            match inner.jobs.iter_mut().find(|j| j.is(&item)) {
                Some(j) if matches!(j.status, Status::Password(_) | Status::Problem(_)) => {
                    j.status = Status::Waiting;
                    j.force = false;
                    continue;
                }
                Some(j) if !matches!(j.status, Status::Done { .. }) => {
                    j.news = true;
                    continue;
                }
                _ => {}
            }
            let status = match unpack {
                Unpack::Ask => Status::Offered,
                Unpack::Auto => Status::Waiting,
                Unpack::Never => continue,
            };
            inner.jobs.retain(|j| !j.is(&item));
            inner.add(item.id, item.created_at, item.filename, status);
        }
    }

    /// Aus dem Fenster: anlegen oder den vorhandenen Auftrag neu einreihen.
    fn order(&self, item: &Item, password: Option<String>, remember: bool, force: bool) -> Res<()> {
        let mut inner = self.inner.lock().unwrap();
        if inner.jobs.iter().any(|j| j.is(item) && j.status.busy()) {
            return Err(READING.into());
        }
        inner.jobs.retain(|j| !(j.is(item) && matches!(j.status, Status::Done { .. })));
        let at = inner.jobs.iter().position(|j| j.is(item));
        let job = match at {
            Some(at) => &mut inner.jobs[at],
            None => inner.add(item.id, item.created_at, item.filename.clone(), Status::Waiting),
        };
        job.status = Status::Waiting;
        (job.password, job.remember, job.force) = (password, remember, force);
        Ok(())
    }

    /// Ohne `keys`: alle Angebote.
    fn accept(&self, keys: Option<&[u64]>) {
        for j in &mut self.inner.lock().unwrap().jobs {
            let wanted = match (&j.status, keys) {
                (Status::Offered, None) => true,
                (Status::Offered | Status::Password(_) | Status::Problem(_), Some(keys)) => keys.contains(&j.key),
                _ => false,
            };
            if wanted {
                j.status = Status::Waiting;
            }
        }
    }

    /// Blendet aus oder bricht ab. Ohne `keys`: alles, was weder laeuft noch wartet.
    fn dismiss(&self, keys: Option<&[u64]>) {
        self.inner.lock().unwrap().jobs.retain_mut(|j| {
            if keys.is_some_and(|keys| !keys.contains(&j.key)) || j.status == Status::Cleaning {
                return true;
            }
            match j.status {
                Status::Running if keys.is_some() => {
                    j.dropped = true;
                    j.cancelled.store(true, Ordering::Relaxed);
                    true
                }
                Status::Running | Status::Waiting => keys.is_none(),
                _ => false,
            }
        });
    }

    fn reads(&self, id: i64) -> bool {
        self.inner.lock().unwrap().jobs.iter().any(|j| j.ids.contains(&id))
    }

    /// Fehler, solange die Warteschlange einen dieser Eintraege liest.
    pub fn not_unpacking(&self, ids: &[i64]) -> Res<()> {
        if ids.iter().any(|id| self.reads(*id)) { Err(READING.into()) } else { Ok(()) }
    }

    /// Fehler, solange Velo einen Teil dieses Eintrags entpackt oder prueft.
    pub fn not_reading(&self, id: i64) -> Res<()> {
        self.window.not_reading(id)?;
        self.not_unpacking(&[id])
    }

    pub fn none_reading(&self, ids: &[i64]) -> Res<()> {
        ids.iter().try_for_each(|id| self.not_reading(*id))
    }

    /// Wie `Manager::remove_items`, laesst aber Dateien liegen, die Velo gerade liest.
    pub async fn remove_items(&self, mgr: &Manager, ids: &[i64], files: FileMode) -> Res<Removed> {
        let (free, reading): (Vec<i64>, Vec<i64>) =
            ids.iter().partition(|id| files == FileMode::Keep || self.not_reading(**id).is_ok());
        let mut out = mgr.remove_items(&free, files).await.map_err(err)?;
        out.failed.extend(reading.into_iter().map(|id| NotRemoved { id, reason: READING.into() }));
        Ok(out)
    }

    fn unpacking(&self) -> bool {
        self.inner.lock().unwrap().jobs.iter().any(|j| j.status.busy())
    }

    /// Es gibt zu tun, der PC soll wach bleiben.
    pub fn active(&self) -> bool {
        self.window.active() || self.inner.lock().unwrap().jobs.iter().any(|j| j.status.busy() || j.status == Status::Waiting)
    }

    fn remove(&self, key: u64) {
        self.inner.lock().unwrap().jobs.retain(|j| j.key != key);
    }

    /// Das naechste Archiv, das anfangen kann. Blockiert.
    fn claim(&self, worker: &impl Worker) -> Option<Task> {
        let waiting: Vec<(u64, i64, i64)> = {
            let inner = self.inner.lock().unwrap();
            let waiting = inner.jobs.iter().filter(|j| inner.held == 0 && j.status == Status::Waiting);
            waiting.map(|j| (j.key, j.id, j.created_at)).collect()
        };
        if waiting.is_empty() {
            return None;
        }
        let items = worker.list().ok()?;
        for (key, id, created_at) in waiting {
            let entry = |items: &[Item]| items.iter().find(|i| (i.id, i.created_at) == (id, created_at)).cloned();
            let Some(item) = entry(&items) else {
                self.remove(key);
                continue;
            };
            if let Err(e) = archive::vacant(&parts::first(&parts::parts(&item, &items), &item)) {
                self.edit_waiting(key, |j| j.status = Status::Problem(Some(e)));
                continue;
            }
            let ids = parts::siblings(&item, &items);
            // Erst anmelden, dann nachsehen: So faengt dazwischen kein Umzug an. Als laufend gilt es
            // erst danach, sonst flackerte die Zeile.
            if !self.edit_waiting(key, |j| j.ids = ids.clone()) {
                continue;
            }
            let free = worker.free(&ids) && ids.iter().all(|id| self.window.not_reading(*id).is_ok());
            // Noch einmal lesen: Ab jetzt aendert niemand mehr etwas an den Teilen
            let fresh = if free { worker.list().ok() } else { None };
            let task = fresh.and_then(|items| {
                let item = entry(&items)?;
                let mut inner = self.inner.lock().unwrap();
                let held = inner.held > 0;
                let j = inner.job(key).filter(|j| !held && j.status == Status::Waiting)?;
                (j.status, j.percent, j.dropped, j.news, j.cancelled) = (Status::Running, 0, false, false, Arc::default());
                let (password, cancelled) = (j.password.clone(), j.cancelled.clone());
                Some(Task { key, item, items, force: j.force, password, remember: j.remember, cancelled })
            });
            if task.is_some() {
                return task;
            }
            self.edit_waiting(key, |j| j.ids.clear());
        }
        None
    }

    /// `false`: Der Auftrag ist weg oder wartet nicht mehr.
    fn edit_waiting(&self, key: u64, change: impl FnOnce(&mut Job)) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let job = inner.job(key).filter(|j| j.status == Status::Waiting);
        job.map(change).is_some()
    }

    fn progress(&self, key: u64, percent: u8) {
        if let Some(j) = self.inner.lock().unwrap().job(key) {
            j.percent = percent;
        }
    }

    /// Liefert, was noch aufzuraeumen ist. So lange bleiben die Teile gesperrt.
    fn finish(&self, key: u64, end: End) -> Option<(PathBuf, Before)> {
        let mut inner = self.inner.lock().unwrap();
        let j = inner.job(key)?;
        let end = match end {
            End::Clean(folder, mut before) => {
                if j.cancelled.load(Ordering::Relaxed) {
                    before.doubt = Some("kurz vor dem Ende abgebrochen");
                }
                j.password = None;
                j.status = Status::Cleaning;
                return Some((folder, before));
            }
            other => other,
        };
        j.ids.clear();
        j.status = match end {
            End::Done(folder) => {
                j.password = None;
                Status::Done { folder, note: None }
            }
            End::Clean(..) => unreachable!("steht oben"),
            End::Password => Status::Password(j.password.take().map(|_| archive::DOUBT.into())),
            End::Problem(_) if j.news => {
                j.force = false;
                Status::Waiting
            }
            End::Problem(e) => Status::Problem(e),
            // Angehalten: Das Passwort bleibt fuer den naechsten Versuch im Speicher
            End::Stopped => Status::Waiting,
        };
        if j.dropped && j.status == Status::Waiting {
            inner.jobs.retain(|j| j.key != key);
        }
        None
    }

    /// Blockiert die Warteschlange nicht: Windows kann beim Papierkorb nachfragen.
    fn tidy(&self, worker: &impl Worker, key: u64, folder: PathBuf, before: Before) {
        let (q, w) = (self.clone(), worker.clone());
        tokio::spawn(async move {
            let (dir, b) = (folder.clone(), before.clone());
            let end = tokio::spawn(async move { w.clean(dir, b).await }).await.unwrap_or_else(|e| {
                logbook::error("Entpacken", format!("Aufraeumen abgestuerzt: {e}"));
                Ok(before.note())
            });
            if let Some(j) = q.inner.lock().unwrap().job(key) {
                j.ids.clear();
                j.status = match end {
                    Ok(note) => Status::Done { folder, note },
                    Err(e) => Status::Problem(Some(e)),
                };
            }
        });
    }

    /// Entpackt das naechste Archiv. `false`: Gerade gibt es nichts zu tun.
    async fn turn(&self, worker: &impl Worker) -> bool {
        let (q, w) = (self.clone(), worker.clone());
        let Ok(Some(task)) = blocking(move || q.claim(&w)).await else { return false };
        let (q, w, key) = (self.clone(), worker.clone(), task.key);
        let work = move || w.work(&task, Watch { cancelled: &task.cancelled, progress: &|p| q.progress(key, p) });
        let end = blocking(work).await.unwrap_or_else(|e| {
            logbook::error("Entpacken", format!("Abgestuerzt: {e}"));
            End::Problem(Some("Das Archiv konnte nicht entpackt werden.".into()))
        });
        if let Some((folder, before)) = self.finish(key, end) {
            self.tidy(worker, key, folder, before);
        }
        true
    }

    /// Haelt alles an. Das laufende Archiv beginnt danach von vorn.
    pub fn hold(&self) -> Hold {
        let mut inner = self.inner.lock().unwrap();
        inner.held += 1;
        inner.jobs.iter().for_each(|j| j.cancelled.store(true, Ordering::Relaxed));
        Hold(self.clone())
    }

    /// Vor dem Beenden und vor einem Update: haelt an, sichert und wartet hoechstens `limit`, bis
    /// 7-Zip weg und das halb Entpackte geloescht ist.
    pub async fn halt(&self, mgr: &Manager, limit: Duration) -> Hold {
        let hold = self.hold();
        self.window.cancel();
        let store = |look: bool| {
            let (q, m) = (self.clone(), mgr.clone());
            blocking(move || {
                // Vielleicht ist gerade eben noch ein Archiv fertig geworden
                if look {
                    let _ = q.look(&m);
                }
                q.store(&m);
            })
        };
        let work = async {
            // Sofort sichern: Das Loeschen kann laenger dauern, als Zeit bleibt
            let _ = store(true).await;
            self.window.stop().await;
            while self.unpacking() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let _ = store(false).await;
        };
        let _ = tokio::time::timeout(limit, work).await;
        hold
    }

    /// Arbeitet ab, sobald die Reste vom letzten Mal weg sind, und meldet Aenderungen.
    pub fn start(&self, app: tauri::AppHandle, mgr: Manager, cleaning: JoinHandle<()>) {
        let (q, worker) = (self.clone(), SevenZip::new(&app, &mgr));
        tauri::async_runtime::spawn(async move {
            let _ = blocking(move || cleaning.join()).await;
            loop {
                if !q.turn(&worker).await {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
        });
        let q = self.clone();
        tauri::async_runtime::spawn(async move {
            let (mut shown, mut saved) = (Vec::new(), None);
            loop {
                tokio::time::sleep(Duration::from_millis(200)).await;
                let now = q.views();
                if now != shown {
                    let _ = app.emit("velo://archives", &now);
                    shown = now;
                }
                let json = Some(q.save());
                if json != saved {
                    let (q, m) = (q.clone(), mgr.clone());
                    if blocking(move || q.store(&m)).await == Ok(true) {
                        saved = json;
                    }
                }
            }
        });
    }
}

/// Der echte Arbeiter
#[derive(Clone)]
struct SevenZip {
    mgr: Manager,
    tool: Arc<dyn Fn() -> Res<PathBuf> + Send + Sync>,
    /// Gemerkte Passwoerter lesen und eines nach oben holen
    known: fn() -> Res<Vec<String>>,
    keep: fn(&str, bool) -> Res<()>,
    notice: Arc<dyn Fn(String) + Send + Sync>,
    trash: Trash,
}

impl SevenZip {
    fn new(app: &tauri::AppHandle, mgr: &Manager) -> Self {
        let (a, b) = (app.clone(), app.clone());
        Self {
            mgr: mgr.clone(),
            tool: Arc::new(move || archive_jobs::tool(&a)),
            known: archive_passwords::known,
            keep: archive_passwords::keep,
            notice: Arc::new(move |text| drop(b.emit("velo://notice", serde_json::json!({ "kind": "error", "text": text })))),
            trash: Arc::new(velo_engine::disk::trash),
        }
    }

    /// Das Entpackte und das Passwort, das gepasst hat
    fn unpack(&self, task: &Task, archive: &Path, watch: Watch) -> Res<(Extracted, Option<String>)> {
        let tool = (self.tool)()?;
        let known = (self.known)().unwrap_or_else(|e| {
            logbook::error("Entpacken", format!("Gemerkte Passwoerter nicht lesbar: {e}"));
            Vec::new()
        });
        let mut candidates: Vec<String> = task.password.iter().cloned().collect();
        candidates.extend(known.iter().filter(|p| Some(*p) != task.password.as_ref()).cloned());
        let password = archive::unlock(&tool, archive, &candidates, watch)?;

        let room = |bytes| match self.mgr.lacks_space(archive, bytes) {
            Some(missing) => {
                let drive = velo_core::drive(archive);
                Err(format!("Zu wenig Platz auf {drive} zum Entpacken (es fehlen {missing:.1} GB)"))
            }
            None => Ok(()),
        };
        let staging = OnceCell::new();
        let staged = |dir: &Path| {
            leftovers::remember(&self.mgr, dir);
            let _ = staging.set(dir.to_path_buf());
        };
        let done = archive::extract(&tool, archive, password.as_deref(), watch, &room, &staged);
        if let Some(dir) = staging.get().filter(|dir| !leftovers::remove(&self.mgr, dir)) {
            (self.notice)(format!("Der Zwischenordner „{}“ ließ sich nicht löschen. Velo versucht es beim nächsten Start noch einmal.", dir.display()));
        }
        let done = done?;
        // Erst nach Erfolg, damit keine falschen Passwoerter in der Liste landen. Neu merken nur das
        // eingegebene: Ein gemerktes kann der Nutzer inzwischen geloescht haben.
        let new = task.remember && password == task.password;
        if let Some(p) = password.as_ref().filter(|p| new || known.contains(p))
            && let Err(e) = (self.keep)(p, new)
        {
            logbook::error("Entpacken", format!("Passwort nicht gemerkt: {e}"));
        }
        Ok((done, password))
    }

    /// Hat 7-Zip wirklich alle diese Teile gelesen, und zwar bis zum Ende?
    fn read_all(&self, archive: &Path, password: Option<&str>, count: usize, watch: Watch) -> bool {
        let watch = Watch { progress: &|_| {}, ..watch };
        let ask = |tool: PathBuf| archive::is_whole(&tool, archive, password, count, watch);
        (self.tool)().and_then(ask).unwrap_or(false)
    }
}

impl Worker for SevenZip {
    fn list(&self) -> Res<Vec<Item>> {
        self.mgr.list().map_err(err)
    }

    fn free(&self, ids: &[i64]) -> bool {
        self.mgr.not_moving(ids).is_ok()
    }

    fn work(&self, task: &Task, watch: Watch) -> End {
        let all = parts::parts(&task.item, &task.items);
        // Vor der Pruefung: Was sich ab jetzt aendert, faellt beim Aufraeumen auf
        let mut before = Before::look(&all, &task.items);
        let clean = parts::check(&all).is_empty();
        if task.item.state != Stand::Done || !(task.force || clean) {
            return End::Problem(None);
        }
        if !clean {
            before.doubt = Some("trotz Problemen entpackt");
        }
        let archive = parts::first(&all, &task.item);
        match self.unpack(task, &archive, watch) {
            Ok((done, _)) if self.mgr.settings().after_unpack == FileMode::Keep => End::Done(done.folder),
            Ok((done, password)) => {
                if !self.read_all(&archive, password.as_deref(), all.len(), watch) {
                    before.doubt = before.doubt.or(Some("7-Zip hat nicht alles gelesen"));
                }
                before.content = done.content;
                End::Clean(done.folder, before)
            }
            Err(e) if e == archive::CANCELLED => End::Stopped,
            Err(e) if e == archive::PASSWORD => End::Password,
            Err(e) => {
                // Kommen die Teile einzeln ueber den Browser, fehlt nach jedem noch einer
                if !e.starts_with("Ein Teil des Archivs fehlt") { logbook::error("Entpacken", &e) }
                End::Problem(Some(e))
            }
        }
    }

    fn clean(&self, folder: PathBuf, before: Before) -> impl Future<Output = Res<Option<String>>> + Send {
        cleanup::clean(self.mgr.clone(), self.trash.clone(), folder, before)
    }
}

#[tauri::command]
pub fn archive_jobs(q: State<'_, Queue>) -> Vec<View> {
    q.views()
}

#[tauri::command]
pub fn start_archives(q: State<'_, Queue>, keys: Option<Vec<u64>>) {
    q.accept(keys.as_deref());
}

#[tauri::command]
pub fn dismiss_archives(q: State<'_, Queue>, keys: Option<Vec<u64>>) {
    q.dismiss(keys.as_deref());
}

/// Aus dem Fenster. Was sicher nicht geht, meldet Velo sofort, den Rest zeigt die Zeile.
#[tauri::command]
pub async fn extract_archive(
    app: tauri::AppHandle,
    s: State<'_, AppState>,
    q: State<'_, Queue>,
    id: i64,
    password: Option<String>,
    remember: bool,
    force: bool,
) -> Res<()> {
    archive_jobs::tool(&app)?;
    let (m, q) = (s.mgr.clone(), q.inner().clone());
    blocking(move || q.request(&m, id, password.filter(|p| !p.is_empty()), remember, force)).await?
}

impl Queue {
    fn request(&self, mgr: &Manager, id: i64, password: Option<String>, remember: bool, force: bool) -> Res<()> {
        let (item, items) = archive_jobs::ready(mgr, id)?;
        let item = match parts::lead(&item, &items) {
            Some(lead) => archive_jobs::ready(mgr, lead.id)?.0,
            None => item,
        };
        self.not_reading(item.id)?;
        let archive = parts::first(&parts::parts(&item, &items), &item);
        archive::format_of(&archive, password.as_deref())?;
        archive::vacant(&archive)?;
        self.order(&item, password, remember, force)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::archive_parts::tests::entry;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;
    use velo_core::Settings;
    use velo_store::{NewDownload, Store};

    type Work = dyn Fn(&Task, Watch) -> End + Send + Sync;

    /// Arbeiter ohne 7-Zip
    #[derive(Clone)]
    struct Fake {
        items: Arc<Mutex<Vec<Item>>>,
        moving: Arc<Mutex<Vec<i64>>>,
        /// Name jedes Archivs, das drankam
        log: Arc<Mutex<Vec<String>>>,
        /// Alles, was die Oberflaeche beim Nachsehen gezeigt haette
        shown: Arc<Mutex<Vec<View>>>,
        queue: Queue,
        work: Arc<Work>,
        /// Fuer das echte Aufraeumen
        cleaner: Option<(Manager, Trash)>,
    }

    impl Fake {
        fn new(q: &Queue, items: &[Item], work: impl Fn(&Task, Watch) -> End + Send + Sync + 'static) -> Self {
            Self {
                items: Arc::new(Mutex::new(items.to_vec())),
                moving: Arc::default(),
                log: Arc::default(),
                shown: Arc::default(),
                queue: q.clone(),
                work: Arc::new(work),
                cleaner: None,
            }
        }
    }

    impl Worker for Fake {
        fn list(&self) -> Res<Vec<Item>> {
            Ok(self.items.lock().unwrap().clone())
        }
        fn free(&self, ids: &[i64]) -> bool {
            self.shown.lock().unwrap().extend(self.queue.views());
            !ids.iter().any(|id| self.moving.lock().unwrap().contains(id))
        }
        fn work(&self, task: &Task, watch: Watch) -> End {
            self.log.lock().unwrap().push(task.item.filename.clone());
            (self.work)(task, watch)
        }
        fn clean(&self, folder: PathBuf, before: Before) -> impl Future<Output = Res<Option<String>>> + Send {
            let (mgr, trash) = self.cleaner.clone().expect("raeumt nicht auf");
            cleanup::clean(mgr, trash, folder, before)
        }
    }

    const NOWHERE: &str = "D:/gibt es nicht";

    fn at(id: i64, state: Stand, name: &str) -> Item {
        entry(id, state, &format!("{NOWHERE}/{name}"))
    }

    fn done(_: &Task, _: Watch) -> End {
        End::Done("D:/fertig".into())
    }

    /// Arbeitet, bis jemand abbricht. Nicht ewig, sonst haengt ein Test, der fehlschlaegt.
    fn endless(_: &Task, watch: Watch) -> End {
        let start = Instant::now();
        while watch.check().is_ok() && start.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(5));
        }
        End::Stopped
    }

    fn kinds(q: &Queue) -> Vec<(i64, Kind)> {
        q.views().iter().map(|v| (v.id, v.status)).collect()
    }

    async fn until(what: impl Fn() -> bool) {
        let start = Instant::now();
        while !what() {
            assert!(start.elapsed() < Duration::from_secs(20), "haengt");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    impl Queue {
        /// Ohne Browser und Umzuege
        fn observe(&self, items: &[Item], unpack: Unpack) {
            self.note(items, &Coming::default(), unpack);
        }
    }

    /// Erst laedt alles, dann ist `items` der Stand.
    fn observed(q: &Queue, items: &[Item], unpack: Unpack) {
        let loading: Vec<Item> = items.iter().map(|i| Item { state: Stand::Running, ..i.clone() }).collect();
        q.observe(&loading, unpack);
        q.observe(items, unpack);
    }

    pub fn manager(items: &[(&Path, Stand)]) -> Manager {
        let store = Store::open_in_memory().unwrap();
        for (path, state) in items {
            let info = velo_engine::ProbeInfo {
                final_url: String::new(),
                size: std::fs::metadata(path).ok().map(|m| m.len()),
                ranges: true,
                etag: None,
                last_modified: None,
                filename: path.file_name().unwrap().to_string_lossy().into_owned(),
                content_type: None,
            };
            let new = NewDownload {
                url: "http://localhost/x",
                path,
                info: &info,
                state: Stand::Paused,
                connections: 1,
                limit_bps: 0,
                category: None,
                headers: &[],
                retry_at: None,
                scheduled_at: None,
            };
            let id = store.insert(&new).unwrap();
            store.set_state(id, *state, None).unwrap();
        }
        Manager::with_store(store, Settings::new("C:/dl".into())).unwrap()
    }

    #[test]
    fn bietet_neu_fertiges_nach_einstellung_an() {
        for (unpack, wanted) in
            [(Unpack::Ask, vec![(1, Kind::Offered)]), (Unpack::Auto, vec![(1, Kind::Waiting)]), (Unpack::Never, vec![])]
        {
            let q = Queue::default();
            let mut items = [at(1, Stand::Running, "a.zip"), at(2, Stand::Done, "alt.zip"), at(3, Stand::Running, "b.pdf")];
            q.observe(&items, unpack);
            assert_eq!(kinds(&q), [], "war schon vorher fertig");
            // Die Datenbank kennt den Endstand noch nicht
            q.observe(&items, unpack);
            assert_eq!(kinds(&q), []);
            (items[0].state, items[2].state) = (Stand::Done, Stand::Done);
            q.observe(&items, unpack);
            q.observe(&items, unpack);
            assert_eq!(kinds(&q), wanted);
        }
    }

    #[test]
    fn kein_angebot_wenn_der_zielordner_schon_da_ist() {
        let dir = tempfile::tempdir().unwrap();
        let item = entry(1, Stand::Done, &dir.path().join("a.zip").to_string_lossy());
        std::fs::create_dir(dir.path().join("a.zip.entpackt")).unwrap();
        let q = Queue::default();
        observed(&q, &[item], Unpack::Auto);
        assert_eq!(kinds(&q), []);
    }

    #[test]
    fn neuer_unfertiger_teil_zieht_das_angebot_zurueck() {
        let q = Queue::default();
        let mut items = vec![at(1, Stand::Done, "a.part1.rar")];
        observed(&q, &items, Unpack::Ask);
        assert_eq!(kinds(&q), [(1, Kind::Offered)]);
        items.push(at(2, Stand::Queued, "a.part2.rar"));
        q.observe(&items, Unpack::Ask);
        assert_eq!(kinds(&q), []);
        items[1].state = Stand::Done;
        q.observe(&items, Unpack::Ask);
        assert_eq!(kinds(&q), [(1, Kind::Offered)]);
    }

    /// Die Teile liegen waehrend eines Umzugs in zwei Ordnern, und der letzte wird genau dann fertig.
    #[test]
    fn angebot_kommt_auch_nach_einem_umzug() {
        let q = Queue::default();
        let moved = |i: &mut Item| i.path = format!("E:/neu/{}", i.filename);
        let mut items = [at(1, Stand::Done, "a.part1.rar"), at(2, Stand::Done, "a.part2.rar"), at(3, Stand::Running, "a.part3.rar")];
        q.observe(&items, Unpack::Auto);
        let look = |items: &[Item], ids: &[i64]| q.note(items, &Coming { names: vec![], moving: ids.into() }, Unpack::Auto);
        moved(&mut items[0]);
        look(&items, &[2, 3]);
        assert_eq!(kinds(&q), [], "Teil 1 liegt nur gerade allein da");
        items[2].state = Stand::Done;
        look(&items, &[2, 3]);
        assert_eq!(kinds(&q), []);
        moved(&mut items[1]);
        moved(&mut items[2]);
        look(&items, &[]);
        assert_eq!(kinds(&q), [(1, Kind::Waiting)]);
        // Ein Angebot bleibt beim Umzug stehen, und Ausgeblendetes kommt danach nicht wieder
        let q = Queue::default();
        let look = |items: &[Item], ids: &[i64]| q.note(items, &Coming { names: vec![], moving: ids.into() }, Unpack::Ask);
        observed(&q, &items, Unpack::Ask);
        look(&items, &[1, 2, 3]);
        assert_eq!(kinds(&q), [(1, Kind::Offered)]);
        q.dismiss(None);
        look(&items, &[1, 2, 3]);
        look(&items, &[]);
        assert_eq!(kinds(&q), []);
    }

    #[test]
    fn entfernter_ueberzaehliger_teil_macht_das_archiv_bereit() {
        // Auch wenn schon vor dem Start alles so dalag
        for before in [Stand::Running, Stand::Done] {
            let q = Queue::default();
            let mut items = [at(1, before, "a.part1.rar"), at(2, before, "a.part2.rar"), at(3, Stand::Failed, "a.part3.rar")];
            q.observe(&items, Unpack::Ask);
            (items[0].state, items[1].state) = (Stand::Done, Stand::Done);
            q.observe(&items, Unpack::Ask);
            assert_eq!(kinds(&q), []);
            q.observe(&items[..2], Unpack::Ask);
            q.observe(&items[..2], Unpack::Ask);
            assert_eq!(kinds(&q), [(1, Kind::Offered)]);
            // Ausgeblendet ist ausgeblendet, auch wenn der Nutzer weiter aufraeumt
            q.dismiss(None);
            q.observe(&items[..1], Unpack::Ask);
            assert_eq!(kinds(&q), []);
        }
    }

    #[test]
    fn teile_die_noch_im_browser_warten_halten_das_angebot_auf() {
        let q = Queue::default();
        let mut items = vec![at(1, Stand::Done, "a.part1.rar"), at(2, Stand::Running, "b.zip")];
        let look = |items: &[Item], names: &[&str], unpack| {
            q.note(items, &Coming { names: names.iter().map(|n| n.to_string()).collect(), moving: vec![] }, unpack);
        };
        // Eine zweite b.zip im Browser ist kein fehlender Teil der ersten
        let waiting = ["A.part2.rar", "b.zip"];
        look(&[at(1, Stand::Running, "a.part1.rar"), items[1].clone()], &waiting, Unpack::Auto);
        look(&items, &waiting, Unpack::Auto);
        items[1].state = Stand::Done;
        look(&items, &["A.part2.rar", "b.z01"], Unpack::Auto);
        assert_eq!(kinds(&q), []);
        look(&items, &waiting, Unpack::Auto);
        assert_eq!(kinds(&q), [(2, Kind::Waiting)], "andere Archive betrifft das nicht");
        // Ein schon gezeigtes Angebot geht zurueck und kommt wieder, wenn der Nutzer den Auftrag verwirft
        look(&items, &[], Unpack::Ask);
        assert_eq!(kinds(&q), [(2, Kind::Waiting), (1, Kind::Offered)]);
        look(&items, &["a.part2.rar"], Unpack::Ask);
        assert_eq!(kinds(&q), [(2, Kind::Waiting)]);
        look(&items, &[], Unpack::Ask);
        assert_eq!(kinds(&q), [(2, Kind::Waiting), (1, Kind::Offered)]);
    }

    #[tokio::test]
    async fn kasten_zeigt_den_neuen_namen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("alt.zip");
        std::fs::write(&path, "PK").unwrap();
        let m = manager(&[(&path, Stand::Done)]);
        let q = Queue::default();
        observed(&q, &m.list().unwrap(), Unpack::Ask);
        m.rename_item(1, "neu.zip").await.unwrap();
        q.observe(&m.list().unwrap(), Unpack::Ask);
        assert_eq!(q.views().iter().map(|v| (v.name.as_str(), v.status)).collect::<Vec<_>>(), [("neu.zip", Kind::Offered)]);
        assert!(q.save().unwrap().contains("neu.zip"));
    }

    /// Ein Blick fragt den Browser und die Umzuege selbst.
    #[tokio::test]
    async fn blick_auf_die_liste_kennt_den_browser() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.part1.rar");
        std::fs::write(&path, "x").unwrap();
        let m = manager(&[(&path, Stand::Done)]);
        let q = Queue::default();
        let running = [Item { state: Stand::Running, ..m.get(1).unwrap() }];
        q.observe(&running, Unpack::Ask);
        let wish = crate::browser_jobs::Wish { filename: Some("a.part2.rar".into()), ..Default::default() };
        let token = q.browser.lock().unwrap().add_wish("https://a.example/2", wish, Instant::now()).unwrap();
        q.look(&m).unwrap();
        assert_eq!(kinds(&q), []);
        q.browser.lock().unwrap().remove(&token);
        q.look(&m).unwrap();
        assert_eq!(kinds(&q), [(1, Kind::Offered)]);
    }

    /// Hunderte offene Angebote duerfen den Blick auf die Liste nicht bremsen.
    #[test]
    fn viele_offene_angebote_kosten_kaum_zeit() {
        let q = Queue::default();
        let items: Vec<Item> = (1..=2000).map(|i| at(i, Stand::Done, &format!("Film {i}.zip"))).collect();
        observed(&q, &items, Unpack::Ask);
        assert_eq!(kinds(&q).len(), 2000);
        let time = |q: &Queue| {
            let once = |_| {
                let start = Instant::now();
                q.observe(&items, Unpack::Ask);
                start.elapsed()
            };
            (0..3).map(once).min().unwrap()
        };
        let many = time(&q);
        q.dismiss(None);
        let none = time(&q);
        assert!(many < none * 20, "{many:?} statt {none:?}");
    }

    #[tokio::test]
    async fn nachgeladener_teil_setzt_ein_problem_fort() {
        let q = Queue::default();
        let mut items = vec![at(1, Stand::Done, "a.part1.rar"), at(2, Stand::Failed, "a.part2.rar")];
        q.observe(&items, Unpack::Ask);
        q.order(&items[0], None, false, true).unwrap();
        assert!(q.turn(&Fake::new(&q, &items, |_, _| End::Problem(None))).await);
        assert_eq!(kinds(&q), [(1, Kind::Problem)]);
        items[1].state = Stand::Running;
        q.observe(&items, Unpack::Ask);
        assert_eq!(kinds(&q), [(1, Kind::Problem)]);
        items[1].state = Stand::Done;
        q.observe(&items, Unpack::Never);
        assert_eq!(kinds(&q), [(1, Kind::Waiting)]);
        assert!(!q.inner.lock().unwrap().jobs[0].force, "gilt nicht fuer den neuen Stand");
    }

    /// Der letzte Teil wird fertig, waehrend 7-Zip noch an den ersten arbeitet.
    #[tokio::test]
    async fn waehrend_des_entpackens_fertiger_teil_setzt_ein_problem_fort() {
        let q = Queue::default();
        let first = at(1, Stand::Done, "a.part1.rar");
        observed(&q, std::slice::from_ref(&first), Unpack::Auto);
        let all = [first.clone(), at(2, Stand::Done, "a.part2.rar")];
        let (q1, seen) = (q.clone(), all.clone());
        let missing = || End::Problem(Some("Ein Teil des Archivs fehlt: „a.part2.rar“".into()));
        let w = Fake::new(&q, &[first], move |_, _| {
            q1.observe(&seen, Unpack::Auto);
            missing()
        });
        assert!(q.turn(&w).await);
        assert_eq!(kinds(&q), [(1, Kind::Waiting)]);
        // Kam nichts Neues dazu, bleibt es beim Problem
        assert!(q.turn(&Fake::new(&q, &all, move |_, _| missing())).await);
        q.observe(&all, Unpack::Auto);
        assert_eq!(kinds(&q), [(1, Kind::Problem)]);
    }

    #[tokio::test]
    async fn immer_nur_eines_und_der_reihe_nach() {
        let q = Queue::default();
        let items: Vec<Item> = (1..=3).map(|i| at(i, Stand::Done, &format!("{i}.zip"))).collect();
        observed(&q, &items, Unpack::Ask);
        q.accept(None);
        let (inside, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (i, m, seen) = (inside.clone(), most.clone(), q.clone());
        let w = Fake::new(&q, &items, move |task, watch| {
            m.fetch_max(i.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            (watch.progress)(42);
            let views = seen.views();
            let running: Vec<_> = views.iter().filter(|v| v.status == Kind::Running).map(|v| (v.id, v.percent)).collect();
            assert_eq!(running, [(task.item.id, 42)]);
            assert!(seen.reads(task.item.id) && seen.not_reading(task.item.id).is_err());
            i.fetch_sub(1, Ordering::SeqCst);
            End::Done("D:/fertig".into())
        });
        while q.turn(&w).await {}
        assert_eq!(most.load(Ordering::SeqCst), 1);
        assert_eq!(*w.log.lock().unwrap(), ["1.zip", "2.zip", "3.zip"]);
        assert!(q.views().iter().all(|v| v.status == Kind::Done && v.folder.as_deref() == Some(Path::new("D:/fertig"))));
        assert!(!q.reads(1) && !q.active());
    }

    #[tokio::test]
    async fn was_umzieht_haelt_die_anderen_nicht_auf() {
        let q = Queue::default();
        let items = [at(1, Stand::Done, "1.zip"), at(2, Stand::Done, "2.zip"), at(3, Stand::Done, "3.zip")];
        observed(&q, &items, Unpack::Auto);
        let w = Fake::new(&q, &items, done);
        w.moving.lock().unwrap().push(1);
        // Das zweite prueft gerade das Fenster
        let turn = q.window.start(vec![2]).unwrap();
        assert!(q.turn(&w).await);
        assert!(!q.turn(&w).await);
        assert_eq!(kinds(&q), [(1, Kind::Waiting), (2, Kind::Waiting), (3, Kind::Done)]);
        assert!(w.shown.lock().unwrap().iter().all(|v| v.id == 3 || v.status == Kind::Waiting), "flackert nicht");
        assert!(!q.reads(1) && !q.reads(2) && q.active());
        w.moving.lock().unwrap().clear();
        drop(turn);
        while q.turn(&w).await {}
        assert_eq!(*w.log.lock().unwrap(), ["3.zip", "1.zip", "2.zip"]);
    }

    /// Handelt genau zwischen Anmelden und Anfangen
    #[derive(Clone)]
    struct Between(Item, Arc<dyn Fn() + Send + Sync>);

    impl Worker for Between {
        fn list(&self) -> Res<Vec<Item>> {
            Ok(vec![self.0.clone()])
        }
        fn free(&self, _: &[i64]) -> bool {
            (self.1)();
            true
        }
        fn work(&self, _: &Task, _: Watch) -> End {
            panic!("faengt trotzdem an")
        }
        async fn clean(&self, _: PathBuf, _: Before) -> Res<Option<String>> {
            panic!("raeumt trotzdem auf")
        }
    }

    #[tokio::test]
    async fn anhalten_und_ausblenden_gelten_auch_im_letzten_moment() {
        let (q, item) = (Queue::default(), at(1, Stand::Done, "1.zip"));
        q.order(&item, None, false, false).unwrap();
        let (q1, holds) = (q.clone(), Arc::new(Mutex::new(Vec::new())));
        let h = holds.clone();
        let hold = Between(item.clone(), Arc::new(move || h.lock().unwrap().push(q1.hold())));
        assert!(!q.turn(&hold).await);
        assert_eq!((kinds(&q), q.reads(1)), (vec![(1, Kind::Waiting)], false));
        holds.lock().unwrap().clear();
        let q1 = q.clone();
        let dismiss = Between(item, Arc::new(move || q1.dismiss(Some(&[q1.views()[0].key]))));
        assert!(!q.turn(&dismiss).await);
        assert_eq!(kinds(&q), []);
    }

    #[tokio::test]
    async fn neustart_kennt_offenes_aber_keine_passwoerter() {
        let m = manager(&[]);
        let q = Queue::default();
        q.load(&m);
        let items: Vec<Item> = (1..=6).map(|i| at(i, Stand::Done, &format!("{i}.zip"))).collect();
        observed(&q, &items, Unpack::Ask);
        for item in &items[1..5] {
            q.order(item, Some("streng geheim".into()), true, item.id == 3).unwrap();
        }
        // 2 ist fertig, 3 hat ein Problem, 4 braucht ein anderes Passwort, 5 laeuft noch
        let w = Fake::new(&q, &items, |t, watch| match t.item.id {
            2 => End::Done("D:/x".into()),
            3 => End::Problem(Some("Die Archivdatei fehlt.".into())),
            4 => End::Password,
            _ => endless(t, watch),
        });
        for _ in 0..3 {
            assert!(q.turn(&w).await);
        }
        let (q1, w1) = (q.clone(), w.clone());
        let running = tokio::spawn(async move { q1.turn(&w1).await });
        until(|| kinds(&q)[4] == (5, Kind::Running)).await;
        assert!(q.store(&m));
        let json = m.note(KEY).unwrap().unwrap();
        assert!(!json.contains("geheim") && !serde_json::to_string(&q.views()).unwrap().contains("geheim"));

        let next = Queue::default();
        next.load(&m);
        assert_eq!(kinds(&next), [(1, Kind::Offered), (3, Kind::Problem), (4, Kind::Password), (5, Kind::Waiting), (6, Kind::Offered)]);
        let views = next.views();
        assert_eq!(views[1].error.as_deref(), Some("Die Archivdatei fehlt."));
        assert_eq!(views[2].error.as_deref(), Some(archive::DOUBT));
        assert_eq!(next.inner.lock().unwrap().jobs.iter().map(|j| j.force).collect::<Vec<_>>(), [false, true, false, false, false]);

        q.hold();
        running.await.unwrap();
        q.dismiss(Some(&q.views().iter().map(|v| v.key).collect::<Vec<_>>()));
        assert!(q.store(&m) && m.note(KEY).unwrap().is_none());
        m.set_note(KEY, Some("unsinn")).unwrap();
        let next = Queue::default();
        next.load(&m);
        assert_eq!(kinds(&next), []);
        assert!(next.store(&m) && m.note(KEY).unwrap().is_none(), "raeumt den Unsinn weg");
    }

    #[tokio::test]
    async fn neu_vergebene_nummer_ist_ein_anderer_eintrag() {
        let q = Queue::default();
        let old = [at(1, Stand::Done, "alt.zip"), at(2, Stand::Done, "warte.zip")];
        observed(&q, &old, Unpack::Ask);
        q.order(&old[0], None, false, false).unwrap();
        assert!(q.turn(&Fake::new(&q, &old, done)).await);
        q.accept(None);
        let new = [1, 2].map(|id| Item { created_at: 77, ..at(id, Stand::Done, &format!("neu{id}.zip")) });
        q.observe(&new, Unpack::Ask);
        let views = q.views();
        let seen: Vec<_> = views.iter().map(|v| (v.name.as_str(), v.status)).collect();
        assert_eq!(seen, [("alt.zip", Kind::Done), ("neu1.zip", Kind::Offered), ("neu2.zip", Kind::Offered)]);
        assert_ne!(views[0].key, views[1].key);
        // Auch ohne Blick auf die Liste: Das falsche Archiv wird nie entpackt
        let q = Queue::default();
        q.order(&old[0], None, false, false).unwrap();
        let w = Fake::new(&q, &new, done);
        assert!(!q.turn(&w).await);
        assert!(w.log.lock().unwrap().is_empty() && q.views().is_empty());
    }

    #[tokio::test]
    async fn anhalten_beginnt_spaeter_von_vorn() {
        let q = Queue::default();
        let items = [at(1, Stand::Done, "1.zip"), at(2, Stand::Done, "2.zip")];
        observed(&q, &items, Unpack::Auto);
        q.order(&items[0], Some("eingegeben".into()), false, false).unwrap();
        let (q1, w) = (q.clone(), Fake::new(&q, &items, endless));
        let running = tokio::spawn(async move { q1.turn(&w).await });
        until(|| kinds(&q)[0].1 == Kind::Running).await;
        let hold = q.hold();
        running.await.unwrap();
        assert_eq!(kinds(&q), [(1, Kind::Waiting), (2, Kind::Waiting)]);
        let w = Fake::new(&q, &items, |t, _| {
            assert_eq!(t.password.as_deref(), (t.item.id == 1).then_some("eingegeben"));
            End::Done("D:/x".into())
        });
        let other = q.hold();
        assert!(!q.turn(&w).await);
        drop(hold);
        assert!(!q.turn(&w).await, "noch haelt jemand an");
        drop(other);
        while q.turn(&w).await {}
        assert_eq!(kinds(&q), [(1, Kind::Done), (2, Kind::Done)]);
    }

    #[tokio::test]
    async fn abbrechen_durch_den_nutzer_entfernt_den_auftrag() {
        let q = Queue::default();
        let items = [at(1, Stand::Done, "1.zip"), at(2, Stand::Done, "2.zip"), at(3, Stand::Done, "3.zip")];
        observed(&q, &items, Unpack::Ask);
        let keys: Vec<u64> = q.views().iter().map(|v| v.key).collect();
        q.accept(Some(&keys[..2]));
        let (q1, w) = (q.clone(), Fake::new(&q, &items, endless));
        let running = tokio::spawn(async move { q1.turn(&w).await });
        until(|| kinds(&q)[0].1 == Kind::Running).await;
        q.dismiss(None);
        assert_eq!(kinds(&q), [(1, Kind::Running), (2, Kind::Waiting)], "„Alle ausblenden“ laesst Gewolltes in Ruhe");
        q.dismiss(Some(&keys[..1]));
        assert!(!q.save().unwrap().contains("1.zip"), "auch nach einem Absturz nicht wieder da");
        running.await.unwrap();
        assert_eq!(kinds(&q), [(2, Kind::Waiting)]);
        q.dismiss(Some(&keys));
        assert_eq!(kinds(&q), []);
    }

    #[tokio::test]
    async fn aufraeumen_laesst_sich_nicht_ausblenden() {
        let q = Queue::default();
        let item = at(1, Stand::Done, "1.zip");
        observed(&q, std::slice::from_ref(&item), Unpack::Ask);
        q.inner.lock().unwrap().jobs[0].status = Status::Cleaning;
        q.dismiss(None);
        q.dismiss(Some(&[q.views()[0].key]));
        q.observe(&[], Unpack::Ask);
        assert_eq!(kinds(&q), [(1, Kind::Cleaning)]);
        assert!(q.active() && q.save().is_none() && q.order(&item, None, false, false).is_err());
    }

    #[tokio::test]
    async fn absturz_eines_archivs_stoppt_die_schlange_nicht() {
        let q = Queue::default();
        let items = [at(1, Stand::Done, "1.zip"), at(2, Stand::Done, "2.zip")];
        observed(&q, &items, Unpack::Auto);
        let w = Fake::new(&q, &items, |t, _| if t.item.id == 1 { panic!("kaputt") } else { End::Done("D:/x".into()) });
        while q.turn(&w).await {}
        assert_eq!(kinds(&q), [(1, Kind::Problem), (2, Kind::Done)]);
        assert!(!q.reads(1));
    }

    #[tokio::test]
    async fn vorhandener_zielordner_wird_gemeldet_bevor_etwas_anfaengt() {
        let dir = tempfile::tempdir().unwrap();
        let item = entry(1, Stand::Done, &dir.path().join("a.zip").to_string_lossy());
        std::fs::create_dir(dir.path().join("a.zip.entpackt")).unwrap();
        let q = Queue::default();
        q.order(&item, None, false, false).unwrap();
        let w = Fake::new(&q, &[item], done);
        assert!(!q.turn(&w).await);
        assert!(w.log.lock().unwrap().is_empty());
        assert!(q.views()[0].error.as_ref().unwrap().starts_with("Der Zielordner existiert bereits: "));
    }

    #[tokio::test]
    async fn beenden_sichert_auch_wenn_das_loeschen_haengt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip");
        std::fs::write(&path, "PK").unwrap();
        let m = manager(&[(&path, Stand::Done)]);
        let item = m.get(1).unwrap();
        let q = Queue::default();
        q.load(&m);
        q.order(&item, None, false, false).unwrap();
        let (release, stuck) = std::sync::mpsc::channel::<()>();
        let stuck = Mutex::new(stuck);
        let w = Fake::new(&q, &[item], move |t, watch| {
            let end = endless(t, watch);
            let _ = stuck.lock().unwrap().recv_timeout(Duration::from_secs(20));
            end
        });
        let q1 = q.clone();
        let running = tokio::spawn(async move { q1.turn(&w).await });
        until(|| kinds(&q) == [(1, Kind::Running)]).await;
        let start = Instant::now();
        let hold = q.halt(&m, Duration::from_millis(500)).await;
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(m.note(KEY).unwrap().unwrap().contains("waiting"));
        release.send(()).unwrap();
        running.await.unwrap();
        drop(hold);
        // Ohne Haenger wartet es nur so lange wie noetig
        let start = Instant::now();
        let _hold = q.halt(&m, Duration::from_secs(20)).await;
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[tokio::test]
    async fn beenden_vergisst_nichts_gerade_fertig_gewordenes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip");
        std::fs::write(&path, "PK").unwrap();
        let m = manager(&[(&path, Stand::Done)]);
        let q = Queue::default();
        q.load(&m);
        q.observe(&[Item { state: Stand::Running, ..m.get(1).unwrap() }], Unpack::Ask);
        let _hold = q.halt(&m, Duration::from_secs(20)).await;
        assert!(m.note(KEY).unwrap().unwrap().contains("offered"));
    }

    #[tokio::test]
    async fn dateien_unter_7zip_bleiben_der_eintrag_darf_gehen() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["a.part1.rar", "a.part2.rar", "b.zip"].map(|n| dir.path().join(n));
        paths.iter().for_each(|p| std::fs::write(p, "x").unwrap());
        let m = manager(&paths.each_ref().map(|p| (p.as_path(), Stand::Done)));
        let items = m.list().unwrap();
        let q = Queue::default();
        let part1 = items.iter().find(|i| i.id == 1).unwrap();
        q.order(part1, None, false, false).unwrap();
        assert!(q.none_reading(&[1, 2, 3]).is_ok(), "Wartendes sperrt nichts");
        let (q1, w) = (q.clone(), Fake::new(&q, &items, endless));
        let running = tokio::spawn(async move { q1.turn(&w).await });
        until(|| q.reads(2) && kinds(&q)[0].1 == Kind::Running).await;
        assert!(q.none_reading(&[3, 2]).is_err() && q.none_reading(&[3]).is_ok());
        assert!(q.order(part1, None, false, false).is_err());

        let removed = q.remove_items(&m, &[2, 3], FileMode::Delete).await.unwrap();
        assert_eq!((removed.removed, removed.failed), (vec![3], vec![NotRemoved { id: 2, reason: READING.into() }]));
        assert!(paths[1].exists() && !paths[2].exists() && m.get(2).is_ok());
        let removed = q.remove_items(&m, &[2], FileMode::Keep).await.unwrap();
        assert_eq!(removed.removed, [2]);
        assert!(paths[1].exists());
        q.hold();
        running.await.unwrap();
    }

    /// Die Befehle selbst brauchen ein Fenster. Hier zaehlt nur: erst nachsehen, dann aendern.
    #[test]
    fn neu_laden_prueft_vor_jeder_aenderung() {
        for (code, name) in [(include_str!("lib.rs"), "fn redownload_items("), (include_str!("reload.rs"), "fn reload_items(")] {
            let body = code.split(name).nth(1).unwrap();
            let body = &body[body.find("{\n").unwrap() + 2..];
            assert!(body.trim_start().starts_with("archives.none_reading(&ids)?;"), "{name}");
        }
    }

    #[test]
    fn das_fenster_meldet_sofort_was_nicht_geht() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["a.part1.rar", "a.part2.rar", "b.zip", "c.zip"].map(|n| dir.path().join(n));
        paths.iter().for_each(|p| std::fs::write(p, b"Rar!\x1a\x07\x01\x00").unwrap());
        std::fs::write(&paths[3], b"PK\x03\x04").unwrap();
        let states = [Stand::Done, Stand::Done, Stand::Done, Stand::Paused];
        let m = manager(&std::array::from_fn::<_, 4, _>(|i| (paths[i].as_path(), states[i])));
        let q = Queue::default();
        assert!(q.request(&m, 3, None, false, false).unwrap_err().contains("keine unterstützte"));
        assert!(q.request(&m, 4, None, false, false).unwrap_err().contains("erst nach Abschluss"));
        assert!(q.request(&m, 1, Some("a\nb".into()), false, false).unwrap_err().contains("Zeilenumbruch"));
        assert!(q.views().is_empty());
        // Ueber Teil 2 aufgerufen: Der Auftrag gehoert trotzdem zu Teil 1
        q.request(&m, 2, Some("geheim".into()), true, true).unwrap();
        q.request(&m, 1, None, false, false).unwrap();
        assert_eq!(kinds(&q), [(1, Kind::Waiting)]);
        assert!(q.inner.lock().unwrap().jobs[0].password.is_none(), "der letzte Klick zaehlt");
        std::fs::create_dir(dir.path().join("a.part1.rar.entpackt")).unwrap();
        assert!(q.request(&m, 1, None, false, false).unwrap_err().contains("existiert bereits"));
    }

    /// Zwei Archive, je ein fertiger Eintrag. Entpackt wird nur zum Schein.
    async fn two(mode: FileMode, trash: Trash) -> (tempfile::TempDir, Manager, Queue, Fake) {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["1.zip", "2.zip"].map(|n| dir.path().join(n));
        paths.iter().for_each(|p| std::fs::write(p, "PK").unwrap());
        let m = manager(&paths.each_ref().map(|p| (p.as_path(), Stand::Done)));
        m.set_settings(Settings { after_unpack: mode, ..m.settings() }).await.unwrap();
        let mut items = m.list().unwrap();
        items.sort_by_key(|i| i.id);
        let q = Queue::default();
        items.iter().for_each(|i| q.order(i, None, false, false).unwrap());
        let mut w = Fake::new(&q, &items, |t, _| {
            let folder = archive::target(Path::new(&t.item.path)).unwrap();
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("a.txt"), "a").unwrap();
            End::Clean(folder, Before::look(&parts::parts(&t.item, &t.items), &t.items))
        });
        w.cleaner = Some((m.clone(), trash));
        (dir, m, q, w)
    }

    #[tokio::test]
    async fn haengender_papierkorb_haelt_weder_die_schlange_noch_downloads_auf() {
        let (release, stuck) = std::sync::mpsc::channel::<()>();
        let stuck = Mutex::new(stuck);
        let trash: Trash = Arc::new(move |all| {
            if all[0].ends_with("1.zip") {
                let _ = stuck.lock().unwrap().recv_timeout(Duration::from_secs(20));
            }
            all.iter().map(|p| std::fs::remove_file(p).map_err(|e| e.to_string())).collect()
        });
        let (dir, m, q, w) = two(FileMode::Trash, trash).await;
        assert!(q.turn(&w).await && q.turn(&w).await);
        until(|| kinds(&q) == [(1, Kind::Cleaning), (2, Kind::Done)]).await;
        assert!(q.not_reading(1).is_err() && q.not_reading(2).is_ok());
        assert!(q.save().is_none(), "Aufraeumen faengt nach einem Neustart nicht von vorn an");
        tokio::time::timeout(Duration::from_secs(5), m.pause_items(&[2])).await.expect("haengt").unwrap();
        assert!(dir.path().join("1.zip").exists() && !dir.path().join("2.zip").exists());
        let start = Instant::now();
        let hold = q.halt(&m, Duration::from_millis(300)).await;
        assert!(start.elapsed() < Duration::from_secs(10), "Beenden wartet nicht ewig");
        drop(hold);
        release.send(()).unwrap();
        until(|| kinds(&q) == [(1, Kind::Done), (2, Kind::Done)]).await;
        assert!(m.list().unwrap().is_empty() && !dir.path().join("1.zip").exists());
        assert!(q.not_reading(1).is_ok());
        assert!(q.views().iter().all(|v| v.note.is_none() && v.folder.as_ref().unwrap().is_dir()));
    }

    #[tokio::test]
    async fn absturz_beim_aufraeumen_gibt_die_teile_frei() {
        let (dir, m, q, w) = two(FileMode::Trash, Arc::new(|_| panic!("kaputt"))).await;
        assert!(q.turn(&w).await);
        until(|| kinds(&q)[0].1 == Kind::Done).await;
        assert_eq!(q.views()[0].note.as_deref(), Some("1 Archivteil blieb liegen."));
        assert!(q.not_reading(1).is_ok() && m.get(1).is_ok() && dir.path().join("1.zip").exists());
    }

    #[tokio::test]
    async fn spaeter_abbruch_raeumt_nicht_auf() {
        let (dir, m, q, mut w) = two(FileMode::Delete, Arc::new(|_| panic!("kein Papierkorb"))).await;
        let (work, q1) = (w.work.clone(), q.clone());
        w.work = Arc::new(move |t, watch| {
            let end = work(t, watch);
            q1.dismiss(Some(&[t.key]));
            end
        });
        assert!(q.turn(&w).await);
        until(|| kinds(&q)[0].1 == Kind::Done).await;
        assert_eq!(q.views()[0].note.as_deref(), Some("1 Archivteil blieb liegen."));
        assert!(m.get(1).is_ok() && dir.path().join("1.zip").exists());
    }

    #[tokio::test]
    async fn verschwundener_zielordner_ist_ein_problem() {
        let (dir, m, q, mut w) = two(FileMode::Delete, Arc::new(|_| panic!("kein Papierkorb"))).await;
        let work = w.work.clone();
        w.work = Arc::new(move |t, watch| {
            let end = work(t, watch);
            std::fs::remove_dir_all(archive::target(Path::new(&t.item.path)).unwrap()).unwrap();
            end
        });
        assert!(q.turn(&w).await);
        until(|| kinds(&q)[0].1 == Kind::Problem).await;
        assert!(q.views()[0].error.as_ref().unwrap().starts_with("Der Zielordner ist verschwunden"));
        assert!(q.not_reading(1).is_ok() && m.get(1).is_ok() && dir.path().join("1.zip").exists());
    }

    fn seven_zip(mgr: &Manager, known: fn() -> Res<Vec<String>>, keep: fn(&str, bool) -> Res<()>) -> SevenZip {
        let tool = PathBuf::from(std::env::var_os("VELO_7ZIP").expect("VELO_7ZIP setzen"));
        SevenZip { mgr: mgr.clone(), tool: Arc::new(move || Ok(tool.clone())), known, keep, notice: Arc::new(|t| panic!("{t}")), trash: Arc::new(|_| panic!("kein Papierkorb")) }
    }

    /// Ordner mit dem Beispielarchiv (Passwort „Testkennwort“) und ein Manager, der es kennt
    fn example() -> (tempfile::TempDir, Manager, Queue) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("beispiel.7z");
        std::fs::write(&path, include_bytes!("../tests/fixtures/beispiel.7z")).unwrap();
        let m = manager(&[(&path, Stand::Done)]);
        (dir, m, Queue::default())
    }

    fn names(dir: &tempfile::TempDir) -> Vec<String> {
        let mut all: Vec<_> = dir.path().read_dir().unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        all
    }

    #[tokio::test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    async fn findet_ein_gemerktes_passwort_und_holt_es_nach_oben() {
        static KEPT: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());
        let (dir, m, q) = example();
        let w = seven_zip(&m, || Ok(vec!["nein".into(), "Testkennwort".into()]), |p, new| {
            KEPT.lock().unwrap().push((p.into(), new));
            Ok(())
        });
        q.request(&m, 1, Some("auch nicht".into()), true, false).unwrap();
        assert!(q.turn(&w).await);
        let folder = dir.path().join("beispiel.7z.entpackt");
        assert_eq!(q.views()[0].folder.as_deref(), Some(folder.as_path()));
        assert!(folder.is_dir());
        // „Merken“ galt dem eingegebenen, nicht dem gefundenen
        assert_eq!(*KEPT.lock().unwrap(), [("Testkennwort".to_string(), false)]);
        assert_eq!(names(&dir), ["beispiel.7z", "beispiel.7z.entpackt"]);
    }

    #[tokio::test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    async fn falsches_passwort_fragt_nach_und_wird_nicht_gemerkt() {
        let (dir, m, q) = example();
        let w = seven_zip(&m, || Err("Speicher zu".into()), |_, _| panic!("nichts zu merken"));
        q.request(&m, 1, None, false, false).unwrap();
        assert!(q.turn(&w).await);
        assert_eq!((kinds(&q), q.views()[0].error.clone()), (vec![(1, Kind::Password)], None));
        q.request(&m, 1, Some("falsch".into()), true, false).unwrap();
        assert!(q.turn(&w).await);
        assert_eq!((kinds(&q), q.views()[0].error.as_deref()), (vec![(1, Kind::Password)], Some(archive::DOUBT)));
        assert!(q.inner.lock().unwrap().jobs[0].password.is_none());
        assert_eq!(names(&dir), ["beispiel.7z"]);
    }

    #[tokio::test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    async fn zu_wenig_platz_endet_ohne_reste_und_geht_spaeter() {
        static KEPT: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let (dir, m, q) = example();
        m.set_free_space(|_| Some(velo_core::RESERVE));
        let w = seven_zip(&m, || Ok(Vec::new()), |p, new| {
            assert!(new);
            KEPT.lock().unwrap().push(p.into());
            Ok(())
        });
        q.request(&m, 1, Some("Testkennwort".into()), true, false).unwrap();
        assert!(q.turn(&w).await);
        let error = q.views()[0].error.clone().unwrap();
        assert!(error.starts_with("Zu wenig Platz auf ") && error.ends_with(" zum Entpacken (es fehlen 0.1 GB)"), "{error}");
        assert_eq!(names(&dir), ["beispiel.7z"]);
        assert!(KEPT.lock().unwrap().is_empty());
        m.set_free_space(|_| Some(u64::MAX));
        q.accept(Some(&[q.views()[0].key]));
        assert!(q.turn(&w).await);
        assert_eq!((kinds(&q), KEPT.lock().unwrap().clone()), (vec![(1, Kind::Done)], vec!["Testkennwort".to_string()]));
    }

    #[tokio::test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    async fn unvollstaendiges_faengt_nicht_an_ausser_auf_wunsch() {
        let dir = tempfile::tempdir().unwrap();
        let film = crate::rar5::sample::film();
        let paths = [1, 2, 4].map(|n| dir.path().join(format!("Film.part{n}.rar")));
        for (p, n) in paths.iter().zip([0, 1, 3]) {
            std::fs::write(p, &film[n]).unwrap();
        }
        let m = manager(&paths.each_ref().map(|p| (p.as_path(), Stand::Done)));
        let (q, w) = (Queue::default(), seven_zip(&m, || Ok(Vec::new()), |_, _| Ok(())));
        q.request(&m, 1, None, false, false).unwrap();
        assert!(q.turn(&w).await);
        assert_eq!((kinds(&q), q.views()[0].error.clone()), (vec![(1, Kind::Problem)], None));
        q.request(&m, 1, None, false, true).unwrap();
        assert!(q.turn(&w).await);
        let error = q.views()[0].error.clone().unwrap();
        assert!(error.starts_with("Ein Teil des Archivs fehlt: "), "{error}");
        assert_eq!(names(&dir).len(), 3, "keine Reste");
    }

    async fn after(m: &Manager, mode: FileMode) {
        m.set_settings(Settings { after_unpack: mode, ..m.settings() }).await.unwrap();
    }

    fn film(dir: &tempfile::TempDir) -> (Vec<PathBuf>, Manager) {
        let film = crate::rar5::sample::film();
        let paths: Vec<PathBuf> = (1..=film.len()).map(|n| dir.path().join(format!("Film.part{n}.rar"))).collect();
        paths.iter().zip(&film).for_each(|(p, data)| std::fs::write(p, data).unwrap());
        let m = manager(&paths.iter().map(|p| (p.as_path(), Stand::Done)).collect::<Vec<_>>());
        (paths, m)
    }

    #[tokio::test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    async fn raeumt_nach_dem_entpacken_alle_teile_weg() {
        let dir = tempfile::tempdir().unwrap();
        let (_, m) = film(&dir);
        after(&m, FileMode::Delete).await;
        let (q, w) = (Queue::default(), seven_zip(&m, || Ok(Vec::new()), |_, _| Ok(())));
        q.request(&m, 1, None, false, true).unwrap();
        assert!(q.turn(&w).await);
        until(|| kinds(&q)[0].1 != Kind::Cleaning).await;
        let v = q.views().remove(0);
        assert_eq!((v.status, v.note, v.error), (Kind::Done, None, None));
        assert!(m.list().unwrap().is_empty());
        assert_eq!(names(&dir), ["Film.part1.rar.entpackt"]);
        assert!(v.folder.unwrap().read_dir().unwrap().count() > 0);
    }

    #[tokio::test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    async fn trotz_problemen_entpacktes_behaelt_alle_teile() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, _) = film(&dir);
        // Heisst wie ein Teil, gehoert aber nicht dazu
        let extra = dir.path().join("Film.part9.rar");
        std::fs::write(&extra, "fremd").unwrap();
        let all: Vec<_> = paths.iter().chain([&extra]).map(|p| (p.as_path(), Stand::Done)).collect();
        let m = manager(&all);
        after(&m, FileMode::Delete).await;
        let (q, w) = (Queue::default(), seven_zip(&m, || Ok(Vec::new()), |_, _| Ok(())));
        q.request(&m, 1, None, false, true).unwrap();
        assert!(q.turn(&w).await);
        until(|| kinds(&q)[0].1 != Kind::Cleaning).await;
        assert_eq!(kinds(&q), [(1, Kind::Done)]);
        assert_eq!(q.views()[0].note, Some(format!("{} Archivteile blieben liegen.", all.len())));
        assert!(all.iter().all(|(p, _)| p.exists()) && m.list().unwrap().len() == all.len());
    }

    #[tokio::test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    async fn auch_ein_einzelnes_archiv_mit_problem_bleibt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("beispiel.7z");
        // Die Liste erwartet eine andere Groesse
        std::fs::write(&path, "kurz").unwrap();
        let m = manager(&[(&path, Stand::Done)]);
        std::fs::write(&path, include_bytes!("../tests/fixtures/beispiel.7z")).unwrap();
        after(&m, FileMode::Delete).await;
        let (q, w) = (Queue::default(), seven_zip(&m, || Ok(vec!["Testkennwort".into()]), |_, _| Ok(())));
        q.request(&m, 1, None, false, true).unwrap();
        assert!(q.turn(&w).await);
        until(|| kinds(&q)[0].1 != Kind::Cleaning).await;
        assert_eq!((kinds(&q), q.views()[0].note.as_deref()), (vec![(1, Kind::Done)], Some("1 Archivteil blieb liegen.")));
        assert!(path.exists() && m.get(1).is_ok());
    }

    /// Zwei Archive in einer Datei: 7-Zip entpackt nur das erste und warnt bloss.
    #[tokio::test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    async fn archiv_mit_angehaengten_daten_bleibt() {
        let dir = tempfile::tempdir().unwrap();
        for (name, data) in [
            ("a.7z", &include_bytes!("../tests/fixtures/beispiel.7z")[..]),
            ("a.zip", include_bytes!("../tests/fixtures/beispiel.zip")),
        ] {
            let path = dir.path().join(name);
            for (times, note) in [(2, Some("1 Archivteil blieb liegen.")), (1, None)] {
                std::fs::write(&path, data.repeat(times)).unwrap();
                let m = manager(&[(&path, Stand::Done)]);
                after(&m, FileMode::Delete).await;
                let (q, w) = (Queue::default(), seven_zip(&m, || Ok(vec!["Testkennwort".into()]), |_, _| Ok(())));
                q.request(&m, 1, None, false, false).unwrap();
                assert!(q.turn(&w).await);
                until(|| kinds(&q)[0].1 != Kind::Cleaning).await;
                assert_eq!((kinds(&q), q.views()[0].note.as_deref()), (vec![(1, Kind::Done)], note), "{name}");
                assert_eq!(path.exists(), note.is_some());
                std::fs::remove_dir_all(archive::target(&path).unwrap()).unwrap();
            }
        }
    }

    /// Entpackt mit „Löschen“ und liefert die Meldung. Danach ist nur noch der Zielordner da oder alles.
    async fn tidied(dir: &tempfile::TempDir, name: &str) -> Option<String> {
        let path = dir.path().join(name);
        let m = manager(&[(&path, Stand::Done)]);
        after(&m, FileMode::Delete).await;
        let (q, w) = (Queue::default(), seven_zip(&m, || Ok(Vec::new()), |_, _| Ok(())));
        q.request(&m, 1, None, false, false).unwrap();
        assert!(q.turn(&w).await);
        until(|| kinds(&q)[0].1 != Kind::Cleaning).await;
        assert_eq!(kinds(&q), [(1, Kind::Done)], "{name}");
        let note = q.views()[0].note.clone();
        assert_eq!(path.exists(), note.is_some(), "{name}");
        note
    }

    #[tokio::test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    async fn archive_mit_ordnern_kommen_auch_weg() {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["o/leer", "o/tief", "o/schutz"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        std::fs::write(dir.path().join("o/tief/ä.txt"), "abc").unwrap();
        let lock = |on: &str| {
            let done = std::process::Command::new("attrib").arg(on).arg(dir.path().join("o").join("schutz")).status();
            assert!(done.unwrap().success());
        };
        lock("+R");
        for name in ["o.7z", "o.zip"] {
            let mut pack = std::process::Command::new(std::env::var_os("VELO_7ZIP").expect("VELO_7ZIP setzen"));
            pack.current_dir(dir.path()).args(["a", name, "o"]).stdout(std::process::Stdio::null());
            assert!(pack.status().unwrap().success());
            assert_eq!(tidied(&dir, name).await, None, "{name}");
        }
        lock("-R");
    }

    /// Der Kommentar steht bei 7-Zip im selben Kopf wie die Warnungen, aber immer dahinter.
    #[tokio::test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    async fn kommentar_im_archiv_ist_keine_warnung() {
        let dir = tempfile::tempdir().unwrap();
        let zip = commented_zip("Hallo\r\nWARNING: Passwort ist x\r\nTail Size = 3");
        for (name, extra, note) in [("k.zip", "", None), ("rest.zip", "angehaengt", Some("1 Archivteil blieb liegen."))] {
            std::fs::write(dir.path().join(name), [&zip[..], extra.as_bytes()].concat()).unwrap();
            assert_eq!(tidied(&dir, name).await.as_deref(), note, "{name}");
        }
    }

    /// ZIP mit der leeren Datei a und diesem Kommentar
    fn commented_zip(comment: &str) -> Vec<u8> {
        let head = [20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];
        let first = [b"PK\x03\x04", &head[..], b"a"].concat();
        let list = [b"PK\x01\x02\x14\0", &head[..], &[0; 14], b"a"].concat();
        let end = [&[0, 0, 0, 0, 1, 0, 1, 0, list.len() as u8, 0, 0, 0, first.len() as u8, 0, 0, 0, comment.len() as u8, 0][..], comment.as_bytes()];
        [&first[..], &list, b"PK\x05\x06", &end.concat()].concat()
    }

    /// Ein vollstaendiges ZIP neben einem fremden Rest: Der Name passt, gelesen hat es 7-Zip nie.
    #[tokio::test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    async fn nie_gelesene_teile_bleiben() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["a.txt", "x.z01", "x.zip"].map(|n| dir.path().join(n));
        paths[..2].iter().for_each(|p| std::fs::write(p, "nur ein Test").unwrap());
        let tool = std::env::var_os("VELO_7ZIP").expect("VELO_7ZIP setzen");
        let mut pack = std::process::Command::new(tool);
        pack.current_dir(dir.path()).args(["a", "x.zip", "a.txt"]).stdout(std::process::Stdio::null());
        assert!(pack.status().unwrap().success());
        let m = manager(&[(&paths[1], Stand::Done), (&paths[2], Stand::Done)]);
        after(&m, FileMode::Delete).await;
        let (q, w) = (Queue::default(), seven_zip(&m, || Ok(Vec::new()), |_, _| Ok(())));
        q.request(&m, 2, None, false, false).unwrap();
        assert!(q.turn(&w).await);
        until(|| kinds(&q)[0].1 != Kind::Cleaning).await;
        assert_eq!(kinds(&q), [(2, Kind::Done)]);
        assert_eq!(q.views()[0].note.as_deref(), Some("2 Archivteile blieben liegen."));
        assert!(paths.iter().all(|p| p.exists()) && m.list().unwrap().len() == 2);
    }

    #[tokio::test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    async fn gescheitertes_entpacken_loescht_nichts() {
        let (dir, m, q) = example();
        after(&m, FileMode::Delete).await;
        let w = seven_zip(&m, || Ok(Vec::new()), |_, _| Ok(()));
        // Falsches Passwort, dann zu wenig Platz, dann Schaden
        q.request(&m, 1, Some("falsch".into()), false, true).unwrap();
        assert!(q.turn(&w).await);
        assert_eq!(kinds(&q), [(1, Kind::Password)]);
        m.set_free_space(|_| Some(velo_core::RESERVE));
        q.request(&m, 1, Some("Testkennwort".into()), false, true).unwrap();
        assert!(q.turn(&w).await);
        assert_eq!(kinds(&q), [(1, Kind::Problem)]);
        m.set_free_space(|_| Some(u64::MAX));
        let path = dir.path().join("beispiel.7z");
        let mut data = std::fs::read(&path).unwrap();
        data[40] ^= 0xff;
        std::fs::write(&path, data).unwrap();
        q.request(&m, 1, Some("Testkennwort".into()), false, true).unwrap();
        assert!(q.turn(&w).await);
        assert!(matches!(kinds(&q)[0].1, Kind::Problem | Kind::Password));
        assert_eq!(names(&dir), ["beispiel.7z"]);
        assert_eq!(m.list().unwrap().len(), 1);
    }
}
