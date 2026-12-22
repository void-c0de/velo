//! Abgelaufene Links: Der Download holt einen frischen und laedt an derselben Stelle weiter.
//!
//! - Adresse einer Hoster-Seite: Velo loest sie von selbst neu auf.
//! - Seite, die Velo selbst geoeffnet hatte: Der Browser holt den Link noch einmal (`take_stale`).
//! - Seite, auf der der Nutzer geklickt hat: Dort klickt nur er. Der Download haelt so lange an.
//!
//! Erst wenn feststeht, dass der frische Link zum Geladenen gehoert, ersetzt er den alten.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use velo_engine::Download;
use velo_store::{DownloadRow, State, Store};

use crate::later::End;
use crate::{AddOptions, Error, Item, Located, Manager, Result, has_data, swapped, unix_seconds};

const WAITS: &str = "Der Link ist abgelaufen. Velo wartet auf einen frischen aus dem Browser.";
const GAVE_UP: &str = "Der Link ist abgelaufen. Mit „Fortsetzen“ holt Velo über den Browser einen frischen.";
const CLICK: &str =
    "Der Link ist abgelaufen. Mit „Fortsetzen“ öffnet Velo die Seite, dort klickst du den Download noch einmal an.";

/// So oft von selbst, auch wenn jedes Mal etwas dazukommt
const MAX_REFRESH: u32 = 100;
/// So oft hintereinander darf ein Link ablaufen, bevor ein Platz frei wird
const MAX_UNUSED: u32 = 3;

/// Gegen Endlosschleifen: Der naechste frische Link muss mehr gebracht haben als der letzte.
#[derive(Default)]
struct Tries {
    count: u32,
    /// Geladene Bytes beim letzten Mal
    done: u64,
    /// Seitdem ungenutzt abgelaufene Links
    unused: u32,
}

/// Quelle vor einem noch ungeprueften Link. Steht auch in der Datenbank, sonst waere nach einem
/// Neustart weder bekannt, dass die Pruefung fehlt, noch die alte Adresse.
#[derive(Clone, Serialize, Deserialize)]
struct Before {
    url: String,
    headers: Vec<(String, String)>,
    /// Vom Nutzer angeklickt und nur ueber den Namen zugeordnet: die Meldung davor
    #[serde(default)]
    guess: Option<String>,
    /// Name und Seite dieses Klicks. Sie gelten erst fuer den Eintrag, wenn der Link passt.
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    page: Option<String>,
}

/// Angeklickter Download, der doch nicht zum Eintrag gehoert
pub(crate) struct Rejected {
    url: String,
    opts: AddOptions,
    page: Option<String>,
    /// So wartet der Eintrag weiter auf seinen Klick
    pub text: String,
}

const UNSURE: &str = "frisch:";

fn unsure_key(id: i64) -> String {
    format!("{UNSURE}{id}")
}

/// Die Pruefung eruebrigt sich: Eintrag entfernt oder „Neu laden“.
pub(crate) fn forget_unsure(st: &Store, id: i64) -> velo_store::Result<()> {
    st.delete_kv(&unsure_key(id))
}

pub(crate) struct Refresh {
    tries: HashMap<i64, Tries>,
    /// Nur weiterladen, nie von vorn: Passt der Link nicht zum Geladenen, haelt der Download an
    strict: HashSet<i64>,
    /// Der Link kam noch nicht zum Zug: kein Platz frei, Server ausgelastet, keine Verbindung
    waiting: HashSet<i64>,
    /// Frischer Link, den der Server noch nicht pruefen liess. Dazu die Quelle davor, falls er
    /// doch nicht passt.
    unsure: HashMap<i64, Before>,
    /// Aus der letzten Sitzung von selbst weitergelaufen. Dafuer geht kein Tab auf.
    carried: HashSet<i64>,
    /// Brauchen den Browser: Nummer, und ob das bis zur Nachfrage warten soll
    stale: Vec<(i64, bool)>,
}

impl Refresh {
    pub fn new(carried: HashSet<i64>, st: &Store) -> Result<Self> {
        let notes = st.kv_prefix(UNSURE)?.into_iter();
        let unsure: HashMap<i64, Before> =
            notes.filter_map(|(k, v)| Some((k[UNSURE.len()..].parse().ok()?, serde_json::from_str(&v).ok()?))).collect();
        let strict = unsure.keys().copied().collect();
        Ok(Self { tries: HashMap::new(), strict, waiting: HashSet::new(), unsure, carried, stale: Vec::new() })
    }

    pub fn is_strict(&self, id: i64) -> bool {
        self.strict.contains(&id)
    }

    pub fn is_unsure(&self, id: i64) -> bool {
        self.unsure.contains_key(&id)
    }

    /// Der Start wartet weiter: Laeuft der Link solange ab, war das noch kein Versuch.
    pub fn unused(&mut self, id: i64) {
        self.waiting.insert(id);
    }

    fn is_stale(&self, id: i64) -> bool {
        self.stale.iter().any(|(n, _)| *n == id)
    }

    pub fn forget(&mut self, gone: impl Fn(i64) -> bool) {
        self.tries.retain(|&id, _| !gone(id));
        self.strict.retain(|&id| !gone(id));
        self.waiting.retain(|&id| !gone(id));
        self.unsure.retain(|&id, _| !gone(id));
        self.carried.retain(|&id| !gone(id));
        self.stale.retain(|&(id, _)| !gone(id));
    }

    /// `resumable`: Ohne Fortsetzen bringt ein frischer Link nie mehr als der letzte.
    fn again(&mut self, id: i64, done: u64, resumable: bool) -> bool {
        let waited = self.waiting.remove(&id);
        let t = self.tries.entry(id).or_default();
        // Beim Warten abgelaufen: Das war noch kein Versuch
        if waited && t.unused < MAX_UNUSED {
            t.unused += 1;
            return true;
        }
        let ok = t.count == 0 || resumable && done > t.done && t.count < MAX_REFRESH;
        if ok {
            *t = Tries { count: t.count + 1, done, unused: 0 };
        }
        ok
    }
}

/// Haelt an, bis ein frischer Link kommt?
pub(crate) fn needs_link(row: &DownloadRow) -> bool {
    matches!(row.error.as_deref(), Some(WAITS | GAVE_UP | CLICK))
}

impl Error {
    /// Der Link gehoert nicht oder nicht sicher zu dem, was schon geladen ist.
    pub fn is_other_file(&self) -> bool {
        matches!(self, Error::OtherSize { .. } | Error::OtherPart { .. } | Error::NotSame)
    }

    /// Geht vorbei: Ein spaeterer Versuch mit demselben Link lohnt.
    fn is_passing(&self) -> bool {
        matches!(self, Error::HosterWait(_)) || self.busy().is_some() || self.is_lost()
    }
}

impl Manager {
    /// Der Nutzer will, dass es weitergeht: Die Versuche zaehlen neu.
    pub(crate) fn wake(&self, row: &DownloadRow) {
        let mut r = self.inner.refresh.lock().unwrap();
        r.tries.remove(&row.id);
        r.waiting.remove(&row.id);
        r.carried.remove(&row.id);
        // Nach einem Neustart weiss das nur noch die Meldung
        if needs_link(row) || row.error == Some(Error::NotSame.to_string()) {
            r.strict.insert(row.id);
        }
    }

    /// Angehalten: Fuer diese Eintraege fragt Velo den Browser nicht mehr. Was er noch liefert,
    /// startet sie nicht. Aufrufer halten das Queue-Lock.
    pub(crate) fn stop_asking(&self, wanted: impl Fn(i64) -> bool) -> Result<()> {
        let mut st = self.inner.store.lock().unwrap();
        for row in self.true_rows(&st)? {
            if wanted(row.id) && row.state == State::Paused && row.error.as_deref() == Some(WAITS) {
                self.save_end(&mut st, End::new(row.id, State::Paused, None))?;
            }
        }
        self.inner.refresh.lock().unwrap().stale.retain(|&(id, _)| !wanted(id));
        Ok(())
    }

    /// Wie es weitergeht. `None`: Der Fehler gilt.
    fn after_expiry(&self, id: i64, done: u64, resumable: bool, running: bool, quiet: bool) -> Option<(State, Option<&'static str>)> {
        let (page, click, url) = {
            let st = self.inner.store.lock().unwrap();
            (st.page(id).ok()?, st.click_page(id).ok()?, st.get(id).ok()?.url)
        };
        let mut r = self.inner.refresh.lock().unwrap();
        let next = if page.is_some() {
            r.again(id, done, resumable).then(|| {
                r.stale.push((id, quiet));
                (State::Paused, Some(WAITS))
            })
        } else if running && r.again(id, done, resumable) {
            Some((State::Queued, None))
        } else {
            click.map(|_| (State::Paused, Some(CLICK)))
        }?;
        r.strict.insert(id);
        drop(r);
        self.remembered(&url, true);
        Some(next)
    }

    /// Mitten im Laden. Aufrufer halten `running`.
    pub(crate) fn expired_while_loading(&self, id: i64, done: u64, dl: &Download) -> Option<(State, Option<&'static str>)> {
        let quiet = {
            let mut r = self.inner.refresh.lock().unwrap();
            r.waiting.remove(&id);
            if dl.progress_with(false).received > 0 {
                r.carried.remove(&id);
            }
            r.carried.contains(&id)
        };
        self.after_expiry(id, done, dl.checkpoint_parts().is_some(), true, quiet)
    }

    /// Schon beim Start abgelaufen. Hier war die Adresse gerade erst neu aufgeloest.
    pub(crate) fn expired_at_start(&self, row: &DownloadRow, e: &Error) -> Option<End> {
        // Eine Webseite statt der Datei meldet `locate` als Fall fuer den Browser
        if !matches!(e, Error::Browser { .. }) && !matches!(e, Error::Engine(e) if e.is_expired()) {
            return None;
        }
        let quiet = self.inner.refresh.lock().unwrap().carried.contains(&row.id);
        // „Neu laden“ bleibt vorgemerkt, sein alter Stand zaehlt nicht mehr
        let done = if self.starts_anew(row.id) { 0 } else { row.done_bytes };
        let (state, error) = self.after_expiry(row.id, done, true, false, quiet)?;
        Some(End::new(row.id, state, error))
    }

    fn starts_anew(&self, id: i64) -> bool {
        self.inner.anew.lock().unwrap().contains(&id)
    }

    /// Eintraege, die laden oder fertig sind. Sie brauchen keinen frischen Link.
    pub fn need_no_link(&self) -> Result<HashSet<i64>> {
        // Unter dieser Sperre passen Zustand und Vermerk eines gerade abgelaufenen Links zusammen
        let _running = self.inner.running.lock().unwrap();
        let st = self.inner.store.lock().unwrap();
        let rows = self.true_rows(&st)?;
        Ok(rows.iter().filter(|r| matches!(r.state, State::Running | State::Done)).map(|r| r.id).collect())
    }

    /// Eintraege, deren Seite der Browser noch einmal oeffnen soll. `true`: erst auf Nachfrage,
    /// nach einem Neustart gehen von selbst keine Tabs auf.
    pub fn take_stale(&self) -> Vec<(i64, bool)> {
        std::mem::take(&mut self.inner.refresh.lock().unwrap().stale)
    }

    pub fn has_stale(&self) -> bool {
        !self.inner.refresh.lock().unwrap().stale.is_empty()
    }

    /// Passt die Meldungen an den Browser an: Nur fuer `asked` ist er noch unterwegs, bei den
    /// anderen geht es erst mit „Fortsetzen“ weiter. `true`, wenn sich etwas geaendert hat.
    pub fn browser_works_on(&self, asked: &[i64]) -> Result<bool> {
        let st = self.inner.store.lock().unwrap();
        let mut changed = false;
        for row in st.list()?.iter().filter(|r| r.state == State::Paused) {
            let text = match row.error.as_deref() {
                Some(GAVE_UP) if asked.contains(&row.id) => WAITS,
                // Erst jetzt nachsehen: Der Vermerk entsteht vor dem Zustand
                Some(WAITS) if !asked.contains(&row.id) && !self.inner.refresh.lock().unwrap().is_stale(row.id) => GAVE_UP,
                _ => continue,
            };
            st.set_state(row.id, State::Paused, Some(text))?;
            changed = true;
        }
        Ok(changed)
    }

    /// Eintraege, die der Nutzer auf ihrer Seite noch einmal anklicken muss, damit es weitergeht.
    pub fn to_click(&self) -> Result<Vec<(Item, String)>> {
        let st = self.inner.store.lock().unwrap();
        let mut found = Vec::new();
        for row in st.list()? {
            if row.state == State::Paused
                && row.error.as_deref() == Some(CLICK)
                && let Some(page) = st.click_page(row.id)?
            {
                found.push((Item::from(&row), page));
            }
        }
        Ok(found)
    }

    /// Der Link gehoert zum Eintrag.
    pub(crate) fn link_fits(&self, id: i64) -> Result<()> {
        let st = self.inner.store.lock().unwrap();
        let mut r = self.inner.refresh.lock().unwrap();
        let Some(b) = r.unsure.get(&id) else { return Ok(()) };
        st.batch(|st| {
            b.page.as_ref().map_or(Ok(()), |p| learn_click(st, id, p))?;
            forget_unsure(st, id)
        })?;
        r.unsure.remove(&id);
        Ok(())
    }

    /// Ist noch offen, ob der frische Link zum Eintrag gehoert?
    pub fn is_unsure(&self, id: i64) -> bool {
        self.inner.refresh.lock().unwrap().is_unsure(id)
    }

    /// Merkt sich, auf welcher Seite der Nutzer den frischen Link `url` angeklickt hat. Ist der
    /// noch ungeprueft, behaelt der Eintrag so lange seine alte Seite.
    pub fn note_click(&self, id: i64, url: &str, page: &str) -> Result<()> {
        let st = self.inner.store.lock().unwrap();
        let mut r = self.inner.refresh.lock().unwrap();
        if let Some(b) = r.unsure.get_mut(&id) {
            b.page = Some(page.into());
            st.set_kv(&unsure_key(id), &serde_json::to_string(b).expect("Text ist serialisierbar"))?;
        } else if st.get(id)?.url == url {
            learn_click(&st, id, page)?;
        }
        Ok(())
    }

    /// Der ungeprueft uebernommene Link passt nicht: Es gilt wieder die Quelle davor. War er nur
    /// vermutet, ist er ein eigener Download, siehe `add_rejected`.
    pub(crate) fn take_back(&self, id: i64) -> Option<Rejected> {
        let st = self.inner.store.lock().unwrap();
        let b = self.inner.refresh.lock().unwrap().unsure.remove(&id)?;
        let row = st.get(id).ok()?;
        let _ = st.batch(|st| {
            st.set_source(id, &b.url, &b.headers)?;
            forget_unsure(st, id)
        });
        let opts = AddOptions {
            start: true,
            dir: row.path.parent().map(Into::into),
            filename: b.name,
            headers: row.headers,
            ..Default::default()
        };
        Some(Rejected { url: row.url, opts, page: b.page, text: b.guess? })
    }

    /// Ohne den Server zu fragen: Der Browser hat den Download laengst abgegeben, er muss also in
    /// die Liste. Alles Weitere entscheidet der Start.
    pub(crate) fn add_rejected(&self, r: Rejected) {
        let me = self.clone();
        tokio::spawn(async move {
            match me.add_with(&r.url, r.opts, true, false).await {
                Ok((it, _)) => drop(r.page.map(|p| me.set_click_page(it.id, &p))),
                Err(e) => crate::trace::tell(|| format!("angeklickter Download nicht angelegt: {e}")),
            }
        });
    }

    /// Frische Adresse aus dem Browser: weiter an derselben Stelle. Passt sie nicht, haelt der
    /// Eintrag mit einer Meldung an und behaelt Adresse und Stand. Ist der Server gerade
    /// ausgelastet oder nicht erreichbar, wartet der Eintrag mit ihr, und der Start prueft sie.
    pub async fn refresh_from(&self, id: i64, url: &str, headers: &[(String, String)]) -> Result<Item> {
        self.net_guard()?;
        let row = self.inner.store.lock().unwrap().get(id)?;
        let fits = match self.locate(url, headers, false).await {
            Ok(l) => self.fits(&row, &l).await,
            Err(e) => Err(e),
        };
        match fits {
            Ok(()) => self.adopt(&row, url, headers, None, false, None).await,
            Err(e) if e.is_passing() => self.adopt(&row, url, headers, None, false, Some(&e)).await,
            Err(e) => {
                if e.is_other_file() {
                    let st = self.inner.store.lock().unwrap();
                    if st.get(id)?.state == State::Paused {
                        st.set_state(id, State::Failed, Some(&e.to_string()))?;
                    }
                }
                Err(e)
            }
        }
    }

    /// Zu welchem dieser Eintraege gehoert der Download, den der Nutzer angeklickt hat? Der laedt
    /// damit weiter. `None`: zu keinem oder nicht eindeutig, dann aendert sich nichts.
    pub async fn refresh_any(&self, ids: &[i64], url: &str, headers: &[(String, String)], name: Option<&str>) -> Result<Option<Item>> {
        self.net_guard()?;
        let mut rows = self.inner.store.lock().unwrap().list()?;
        rows.retain(|r| ids.contains(&r.id));
        if rows.is_empty() {
            return Ok(None);
        }
        let l = match self.locate(url, headers, false).await {
            Ok(l) => l,
            // Keine Antwort, solange Velo den Server selbst belegt oder der Hoster eine Frist
            // nennt: Dann zaehlt nur der Name, und der Start prueft, ob es dieselbe Datei ist.
            Err(e) if e.crowded().is_some() || matches!(e, Error::HosterWait(_)) => {
                {
                    // Ohne Namen vom Browser und ohne Groesse faellt auch beim Start kein Irrtum auf.
                    // Und ein noch ungeprueftes Angeklicktes gaebe es danach nirgends mehr.
                    let r = self.inner.refresh.lock().unwrap();
                    let taken = |row: &DownloadRow| row.state == State::Queued && row.url != url && r.is_unsure(row.id);
                    rows.retain(|row| (name.is_some() || row.info.size.is_some()) && !taken(row));
                }
                let known = name.map(Into::into).or_else(|| velo_engine::filename::from_url(url));
                let Some(row) = known.and_then(|n| pick(&rows, &[&n], None)) else { return Err(e) };
                return self.adopt(row, url, headers, name, true, Some(&e)).await.map(Some);
            }
            Err(e) => return Err(e),
        };
        let names = [name, l.filename.as_deref(), Some(&l.info.filename)];
        let Some(row) = pick(&rows, &names.into_iter().flatten().collect::<Vec<_>>(), l.info.size) else { return Ok(None) };
        match self.fits(row, &l).await {
            Ok(()) => self.adopt(row, url, headers, name, true, None).await.map(Some),
            Err(e) if e.is_other_file() => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Fehler, wenn der Link nicht sicher zum Geladenen gehoert. Ohne Geladenes zaehlt die Groesse,
    /// nur „Neu laden“ nimmt auch eine neue Fassung.
    pub(crate) async fn fits(&self, row: &DownloadRow, l: &Located) -> Result<()> {
        let cp = self.inner.store.lock().unwrap().load_checkpoint(row.id)?;
        let anew = self.starts_anew(row.id);
        let cp = cp.filter(|_| !anew && row.done_bytes > 0 && has_data(&row.path, row.info.size));
        swapped(row, &l.info, l.filename.as_deref(), !anew)?;
        let Some(rest) = cp else { return Ok(()) };
        let headers = self.download_headers(&l.info.final_url, &l.headers);
        if self.inner.engine.same_file(&l.info, &row.info, &headers, &row.path, &rest).await? { Ok(()) } else { Err(Error::NotSame) }
    }

    /// Neue Adresse eintragen und einreihen. Wer schon wieder laedt oder fertig ist, braucht sie nicht.
    /// Wen der Nutzer inzwischen angehalten hat, der bleibt es, ausser er hat selbst geklickt.
    /// `busy`: Deshalb liess sich die Adresse noch nicht pruefen.
    async fn adopt(
        &self,
        row: &DownloadRow,
        url: &str,
        headers: &[(String, String)],
        name: Option<&str>,
        clicked: bool,
        busy: Option<&Error>,
    ) -> Result<Item> {
        let _queue = self.inner.queue.lock().await;
        self.not_moving(&[row.id])?;
        self.save_late()?;
        {
            let starting = self.inner.starting.lock().unwrap();
            let mut st = self.inner.store.lock().unwrap();
            let now = st.get(row.id)?;
            if matches!(now.state, State::Running | State::Done) || starting.contains_key(&row.id) {
                return Ok(Item::from(&now));
            }
            let go = clicked || now.state != State::Paused || needs_link(&now);
            // Wartet schon ein ungeprueftes, gilt weiter die Quelle davor
            let before = busy.is_some().then(|| {
                let known = self.inner.refresh.lock().unwrap().unsure.get(&row.id).cloned();
                let text = known.as_ref().and_then(|b| b.guess.clone()).or(now.error.clone().filter(|_| needs_link(&now)));
                let guess = clicked.then(|| text.unwrap_or_else(|| GAVE_UP.into()));
                let before = known.unwrap_or(Before { url: now.url.clone(), headers: now.headers.clone(), guess: None, name: None, page: None });
                Before { guess, name: name.map(Into::into), page: None, ..before }
            });
            st.batch(|st| {
                st.set_source(row.id, url, headers)?;
                match &before {
                    Some(b) => st.set_kv(&unsure_key(row.id), &serde_json::to_string(b)?)?,
                    None => forget_unsure(st, row.id)?,
                }
                if go { st.set_state(row.id, State::Queued, None) } else { Ok(()) }
            })?;
            self.inner.retries.lock().unwrap().remove(&row.id);
            if go
                && let Some(end) = busy.and_then(|e| self.postpone(row.id, e))
            {
                self.save_end(&mut st, end)?;
            }
            if let Some(e) = busy.filter(|_| go) {
                self.note_crowd(row.id, url, e);
            }
            let mut r = self.inner.refresh.lock().unwrap();
            r.carried.remove(&row.id);
            r.strict.insert(row.id);
            match before {
                Some(b) => drop(r.unsure.insert(row.id, b)),
                None => drop(r.unsure.remove(&row.id)),
            }
            // Nach einem Neustart unbekannt: Dieser Link zaehlt als erster Versuch
            r.tries.entry(row.id).or_insert(Tries { count: 1, done: now.done_bytes, unused: 0 });
        }
        self.launch(unix_seconds());
        let starting = self.inner.starting.lock().unwrap().contains_key(&row.id);
        let now = self.get(row.id)?;
        if !starting && now.state == State::Queued {
            self.inner.refresh.lock().unwrap().waiting.insert(row.id);
        }
        Ok(now)
    }
}

/// Wo Velo die Seite selbst wieder oeffnen kann, zaehlt nur die.
fn learn_click(st: &Store, id: i64, page: &str) -> velo_store::Result<()> {
    if st.page(id)?.is_none() { st.set_click_page(id, page) } else { Ok(()) }
}

/// Der eine Eintrag mit diesem Namen, sonst der eine mit genau dieser Groesse. Eine andere Groesse
/// oder Teilnummer schliesst aus, ein Name ohne bekannte Groesse genuegt. Nennt der Server alles
/// gleich, zaehlt der andere Name.
fn pick<'a>(rows: &'a [DownloadRow], names: &[&str], size: Option<u64>) -> Option<&'a DownloadRow> {
    let has = |r: &DownloadRow, name: &str, f: &dyn Fn(&str, &str) -> bool| {
        f(&r.info.filename, name) || r.path.file_name().and_then(|n| n.to_str()).is_some_and(|n| f(n, name))
    };
    let possible: Vec<&DownloadRow> = rows
        .iter()
        .filter(|r| r.info.size.zip(size).is_none_or(|(a, b)| a == b))
        .filter(|r| !names.iter().any(|n| has(r, n, &velo_links::other_number)))
        .collect();
    let named = |name: &&str| -> Vec<&DownloadRow> {
        possible.iter().copied().filter(|r| has(r, name, &|a, b| a.eq_ignore_ascii_case(b))).collect()
    };
    let mut found: Vec<Vec<&DownloadRow>> = names.iter().map(named).filter(|f| !f.is_empty()).collect();
    if found.is_empty() {
        found.push(possible.iter().copied().filter(|r| size.is_some_and(|s| s > 0) && r.info.size == size).collect());
    }
    let mut only = found.iter().filter(|f| f.len() == 1).map(|f| f[0]);
    let first = only.next()?;
    only.all(|r| r.id == first.id).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use velo_engine::ProbeInfo;

    fn row(id: i64, name: &str, size: Option<u64>) -> DownloadRow {
        DownloadRow {
            id,
            url: String::new(),
            path: format!("C:/x/{name}").into(),
            info: ProbeInfo {
                final_url: String::new(),
                size,
                ranges: true,
                etag: None,
                last_modified: None,
                filename: name.into(),
                content_type: None,
            },
            state: State::Paused,
            done_bytes: 1,
            connections: 1,
            limit_bps: 0,
            category: None,
            error: None,
            created_at: 0,
            finished_at: None,
            headers: vec![],
            retry_at: None,
            scheduled_at: None,
            pause_at: None,
            position: id,
        }
    }

    #[test]
    fn zuordnung_ueber_name_oder_groesse_nur_wenn_eindeutig() {
        let rows = [
            row(1, "Film.part1.rar", Some(100)),
            row(2, "Film.part2.rar", Some(100)),
            row(3, "Bild.zip", Some(50)),
            row(4, "ohne.bin", None),
        ];
        for (name, size, erwartet) in [
            ("film.PART2.rar", Some(100), Some(2)),
            ("Bild.zip", Some(50), Some(3)),
            ("Bild.zip", None, Some(3)),
            ("Bild.zip", Some(51), None),
            ("download", Some(50), Some(3)),
            ("download", Some(100), None),
            ("Film.part3.rar", Some(100), None),
            ("ohne.bin", Some(7), Some(4)),
            ("download", Some(7), None),
            ("download", None, None),
            ("download", Some(0), None),
        ] {
            assert_eq!(pick(&rows, &[name], size).map(|r| r.id), erwartet, "{name} {size:?}");
        }
        // Der Server nennt beide gleich, der Browser nicht
        let mut same = [row(1, "a.zip", Some(5)), row(2, "b.zip", Some(5))];
        same.iter_mut().for_each(|r| r.info.filename = "download".into());
        assert_eq!(pick(&same, &["b.zip", "download"], Some(5)).map(|r| r.id), Some(2));
        assert!(pick(&same, &["c.zip", "download"], Some(5)).is_none());
        assert!(pick(&same, &["a.zip", "b.zip"], Some(5)).is_none(), "widerspruechlich");
        let twice = [row(1, "a.zip", Some(5)), row(2, "a.zip", Some(5))];
        assert!(pick(&twice, &["a.zip"], Some(5)).is_none());
    }

    #[test]
    fn nur_solange_jeder_link_etwas_bringt() {
        let mut r = Refresh::new(HashSet::new(), &Store::open_in_memory().unwrap()).unwrap();
        assert!(r.again(1, 0, true) && !r.again(1, 0, true));
        assert!(r.again(1, 5, true) && !r.again(1, 5, true) && !r.again(1, 4, true));
        assert!(r.again(2, 5, false) && !r.again(2, 9, false), "ohne Fortsetzen nur einmal");
        let n = (1..1000).filter(|n| r.again(3, *n, true)).count();
        assert_eq!(n as u32, MAX_REFRESH);
        r.forget(|id| id == 1);
        assert!(r.again(1, 0, true));
    }
}
