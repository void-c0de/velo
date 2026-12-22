//! Befehle zum Entpacken und Pruefen. Es laeuft immer nur ein Auftrag, er laesst sich abbrechen.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{Emitter as _, Manager as _, State};
use velo_core::Item;

use crate::archive::{self, Tested, Watch};
use crate::archive_parts::{self as parts, Kind, Part, Problem};
use crate::{AppState, Res, err, leftovers, rar5};

/// Der laufende Auftrag, falls es einen gibt.
#[derive(Clone, Default)]
pub struct ArchiveJob(Arc<Mutex<Option<Current>>>);

struct Current {
    cancelled: Arc<AtomicBool>,
    /// Eintraege mit den Archivteilen
    ids: Vec<i64>,
}

/// Gibt den Platz frei, sobald der Auftrag endet.
struct Turn {
    job: ArchiveJob,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Turn {
    fn drop(&mut self) {
        *self.job.0.lock().unwrap() = None;
    }
}

impl ArchiveJob {
    fn start(&self, ids: Vec<i64>) -> Res<Turn> {
        let mut slot = self.0.lock().unwrap();
        if slot.is_some() {
            return Err("Velo entpackt oder prüft gerade ein anderes Archiv.".into());
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        *slot = Some(Current { cancelled: cancelled.clone(), ids });
        Ok(Turn { job: self.clone(), cancelled })
    }

    pub fn active(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }

    /// Fehler, solange Velo einen Teil dieses Eintrags liest. Er darf dann nicht wegziehen.
    pub fn not_reading(&self, id: i64) -> Res<()> {
        match &*self.0.lock().unwrap() {
            Some(c) if c.ids.contains(&id) => Err("Das Archiv wird gerade entpackt oder geprüft.".into()),
            _ => Ok(()),
        }
    }

    pub fn cancel(&self) {
        if let Some(c) = &*self.0.lock().unwrap() {
            c.cancelled.store(true, Ordering::Relaxed);
        }
    }

    /// Bricht ab und wartet, bis aufgeraeumt ist.
    pub async fn stop(&self) {
        self.cancel();
        while self.active() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[derive(Serialize)]
pub struct Parts {
    parts: usize,
    problems: Vec<Problem>,
}

#[derive(Serialize)]
pub struct TestResult {
    parts: usize,
    files: usize,
    /// Beschaedigte Dateien im Archiv
    damaged: Vec<String>,
    /// Vielleicht stimmt auch nur das Passwort nicht
    doubt: bool,
    problems: Vec<Problem>,
    /// Was `check_archive_parts` vor der Pruefung gesagt haette. Aendert sich das, gilt sie nicht mehr.
    look: Vec<Problem>,
}

/// In welchen Teilen steckt der Schaden? RAR5 sagt es je Teil, sonst bleiben alle verdaechtig,
/// ueber die sich die kaputte Datei erstreckt.
fn damaged_parts(all: &[Part], t: &Tested, watch: Watch) -> Res<Vec<Problem>> {
    let within = |&(from, to): &(u32, u32)| all.iter().filter(move |p| (from..=to).contains(&p.number)).collect::<Vec<_>>();
    let ranges: Vec<Vec<&Part>> = t.ranges.iter().map(within).collect();
    let mut states: HashMap<u32, Option<bool>> = HashMap::new();
    let mut todo: Vec<&Part> = ranges.iter().filter(|r| r.len() > 1).flatten().copied().collect();
    todo.sort_by_key(|p| p.number);
    todo.dedup_by_key(|p| p.number);
    let size = |p: &Part| std::fs::metadata(&p.path).map_or(0, |m| m.len());
    let total = todo.iter().map(|p| size(p)).sum::<u64>().max(1);
    let (mut read, mut shown) = (0, None);
    for p in todo {
        let before = read;
        let state = rar5::intact(&p.path, |n| {
            read += n;
            let percent = (read * 100 / total).min(100) as u8;
            if shown.replace(percent) != Some(percent) {
                (watch.progress)(percent);
            }
            watch.check().is_ok()
        });
        watch.check()?;
        read = before + size(p);
        states.insert(p.number, state);
    }
    let state = |p: &&&Part| states.get(&p.number).copied().flatten();
    let mut found: Vec<(u32, Problem)> = Vec::new();
    for range in &ranges {
        let bad: Vec<_> = range.iter().filter(|p| range.len() == 1 || state(p) == Some(false)).collect();
        let open: Vec<_> = range.iter().filter(|p| state(p).is_none()).collect();
        let (kind, list) = match (bad.is_empty(), open.is_empty()) {
            (false, _) => (if t.doubt { Kind::Suspect } else { Kind::Damaged }, bad),
            (true, false) => (Kind::Suspect, open),
            _ => (Kind::Suspect, range.iter().collect()),
        };
        found.extend(list.into_iter().map(|p| (p.number, p.problem(kind, None))));
    }
    // Sicher beschaedigt schlaegt verdaechtig
    found.sort_by_key(|(n, p)| (*n, p.kind != Kind::Damaged));
    found.dedup_by_key(|(n, _)| *n);
    Ok(found.into_iter().map(|(_, p)| p).collect())
}

/// Alles, was dem Entpacken im Weg steht: erst die Teile selbst (`found`), dann der Befund von 7-Zip.
fn all_problems(all: &[Part], mut found: Vec<Problem>, t: &Tested, watch: Watch) -> Res<Vec<Problem>> {
    // Alles gelesen und jede Pruefsumme stimmt: Dann taeuscht etwa eine ungewoehnliche Groesse
    if t.clean() {
        return Ok(Vec::new());
    }
    let known = |found: &[Problem], name: &str| found.iter().any(|p| p.name.eq_ignore_ascii_case(name));
    for name in &t.missing {
        if !known(&found, name) {
            let part = all.iter().find(|p| p.name.eq_ignore_ascii_case(name));
            let gone = || Problem { id: None, name: name.clone(), kind: Kind::Missing, detail: None };
            found.push(part.map_or_else(gone, |p| p.problem(Kind::Missing, None)));
        }
    }
    // Steht schon fest, welcher Teil falsch ist, waeren weitere Verdaechtige nur Folgefehler
    let clear = !found.is_empty();
    for p in damaged_parts(all, t, watch)? {
        if !known(&found, &p.name) && (p.kind == Kind::Damaged || !clear) {
            found.push(p);
        }
    }
    Ok(found)
}

/// Der Eintrag und die ganze Liste. Kein Teil des Archivs darf gerade umziehen.
fn ready(s: &AppState, id: i64) -> Res<(Item, Vec<Item>)> {
    let item = s.mgr.get(id).map_err(err)?;
    if item.state != velo_store::State::Done {
        return Err("Das Archiv wird erst nach Abschluss des Downloads entpackt.".into());
    }
    let items = s.mgr.list().map_err(err)?;
    s.mgr.not_moving(&parts::siblings(&item, &items)).map_err(err)?;
    Ok((item, items))
}

/// 7-Zip braucht immer den ersten Teil.
fn first(all: &[Part], item: &Item) -> PathBuf {
    all.iter().find(|p| p.number == 1 && p.path.is_file()).map_or_else(|| PathBuf::from(&item.path), |p| p.path.clone())
}

fn tool(app: &tauri::AppHandle) -> Res<PathBuf> {
    let bundled = app.path().resolve("archive/7z.exe", tauri::path::BaseDirectory::Resource).ok();
    Ok(archive::find_tool(bundled).ok_or(
        "7-Zip fehlt. Installiere eine aktuelle Version von 7-Zip oder verwende den Velo-Installer.",
    )?)
}

/// Fuehrt `work` als einzigen Auftrag im Hintergrund aus.
async fn run<T: Send + 'static>(
    job: &ArchiveJob,
    mgr: &velo_core::Manager,
    ids: Vec<i64>,
    progress: Channel<u8>,
    work: impl FnOnce(Watch) -> Res<T> + Send + 'static,
) -> Res<T> {
    let turn = job.start(ids.clone())?;
    // Erst anmelden, dann nachsehen: So faengt dazwischen kein Umzug an
    mgr.not_moving(&ids).map_err(err)?;
    crate::waiting::blocking(move || {
        let send = |percent| drop(progress.send(percent));
        work(Watch { cancelled: &turn.cancelled, progress: &send })
    })
    .await?
}

/// Schneller Blick auf die Teile, ohne 7-Zip.
#[tauri::command]
pub async fn check_archive_parts(s: State<'_, AppState>, id: i64) -> Res<Parts> {
    let (item, items) = ready(&s, id)?;
    crate::waiting::blocking(move || {
        let all = parts::parts(&item, &items);
        Parts { parts: all.len(), problems: parts::check(&all) }
    })
    .await
}

#[tauri::command]
pub async fn test_archive(
    app: tauri::AppHandle,
    s: State<'_, AppState>,
    job: State<'_, ArchiveJob>,
    id: i64,
    password: Option<String>,
    on_progress: Channel<u8>,
) -> Res<TestResult> {
    let ((item, items), tool) = (ready(&s, id)?, tool(&app)?);
    let ids = parts::siblings(&item, &items);
    run(&job, &s.mgr, ids, on_progress, move |watch| {
        let all = parts::parts(&item, &items);
        let look = parts::check(&all);
        let t = archive::test(&tool, &first(&all, &item), password.as_deref(), watch)?;
        let problems = all_problems(&all, look.clone(), &t, watch)?;
        Ok(TestResult { parts: all.len(), files: t.files, damaged: t.damaged, doubt: t.doubt, problems, look })
    })
    .await
}

#[tauri::command]
pub async fn extract_archive(
    app: tauri::AppHandle,
    s: State<'_, AppState>,
    job: State<'_, ArchiveJob>,
    id: i64,
    password: Option<String>,
    on_progress: Channel<u8>,
) -> Res<String> {
    let ((item, items), tool, mgr) = (ready(&s, id)?, tool(&app)?, s.mgr.clone());
    let ids = parts::siblings(&item, &items);
    run(&job, &s.mgr, ids, on_progress, move |watch| {
        let path = first(&parts::parts(&item, &items), &item);
        let staging = OnceCell::new();
        let staged = |dir: &Path| {
            leftovers::remember(&mgr, dir);
            let _ = staging.set(dir.to_path_buf());
        };
        let done = archive::extract(&tool, &path, password.as_deref(), watch, &|_| Ok(()), &staged);
        if let Some(dir) = staging.get().filter(|dir| !leftovers::remove(&mgr, dir)) {
            let text = format!("Der Zwischenordner „{}“ ließ sich nicht löschen. Velo versucht es beim nächsten Start noch einmal.", dir.display());
            let _ = app.emit("velo://notice", serde_json::json!({ "kind": "error", "text": text }));
        }
        done.map(|p| p.to_string_lossy().into_owned())
    })
    .await
}

#[tauri::command]
pub fn cancel_archive(job: State<'_, ArchiveJob>) {
    job.cancel();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive_parts::tests::listed;

    fn watch(cancelled: &AtomicBool) -> Watch<'_> {
        Watch { cancelled, progress: &|_| {} }
    }

    #[tokio::test]
    async fn nur_ein_auftrag_und_er_laesst_sich_abbrechen() {
        let job = ArchiveJob::default();
        job.cancel(); // nichts zu tun
        let turn = job.start(vec![1, 2]).unwrap();
        assert!(job.active() && job.start(vec![]).is_err());
        assert!(job.not_reading(2).is_err() && job.not_reading(3).is_ok());
        assert!(!turn.cancelled.load(Ordering::Relaxed));
        let worker = std::thread::spawn(move || {
            while !turn.cancelled.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        job.stop().await;
        assert!(!job.active());
        worker.join().unwrap();
        assert!(!job.start(vec![]).unwrap().cancelled.load(Ordering::Relaxed), "der naechste laeuft normal");
    }

    /// `bad`: dieser Teil ist beschaedigt. Liefert Nummer und Art der gemeldeten Teile.
    fn blamed(bad: Option<usize>, ranges: &[(u32, u32)]) -> Vec<(i64, Kind)> {
        let dir = tempfile::tempdir().unwrap();
        let mut film = rar5::sample::film();
        if let Some(i) = bad {
            film[i - 1][1000] ^= 1;
        }
        let names: Vec<String> = (1..=film.len()).map(|i| format!("Film.part{i}.rar")).collect();
        let files: Vec<(&str, &[u8])> = names.iter().zip(&film).map(|(n, d)| (n.as_str(), d.as_slice())).collect();
        let items = listed(dir.path(), &files);
        let t = Tested { ranges: ranges.into(), ..Default::default() };
        let cancelled = AtomicBool::new(false);
        let all = parts::parts(&items[1], &items);
        let found = all_problems(&all, parts::check(&all), &t, watch(&cancelled)).unwrap();
        found.into_iter().map(|p| (p.id.unwrap(), p.kind)).collect()
    }

    #[test]
    fn nennt_genau_den_beschaedigten_teil() {
        assert_eq!(blamed(Some(4), &[(3, u32::MAX)]), [(4, Kind::Damaged)]);
        assert_eq!(blamed(Some(2), &[(1, 3), (3, 5)]), [(2, Kind::Damaged), (3, Kind::Suspect), (5, Kind::Suspect)]);
        // Laesst sich von aussen nicht sagen: alle, die es sein koennen
        assert_eq!(blamed(None, &[(3, u32::MAX)]), [(3, Kind::Suspect), (5, Kind::Suspect)]);
        assert_eq!(blamed(None, &[(1, 2)]), [(1, Kind::Suspect), (2, Kind::Suspect)]);
        assert_eq!(blamed(None, &[(2, 2)]), [(2, Kind::Damaged)]);
    }

    #[test]
    fn fehlende_teile_aus_7zip_kommen_dazu_folgefehler_nicht() {
        let dir = tempfile::tempdir().unwrap();
        let items = listed(dir.path(), &[("a.part1.rar", b"123"), ("a.part2.rar", b"456")]);
        let all = parts::parts(&items[0], &items);
        let t = Tested { missing: vec!["a.part3.rar".into()], ranges: vec![(1, 2)], ..Default::default() };
        let cancelled = AtomicBool::new(false);
        let found = all_problems(&all, parts::check(&all), &t, watch(&cancelled)).unwrap();
        assert_eq!(found, [Problem { id: None, name: "a.part3.rar".into(), kind: Kind::Missing, detail: None }]);
        cancelled.store(true, Ordering::Relaxed);
        assert_eq!(damaged_parts(&all, &t, watch(&cancelled)).unwrap_err(), archive::CANCELLED);
    }

    #[test]
    fn ein_einwandfreier_test_schlaegt_jeden_verdacht() {
        let dir = tempfile::tempdir().unwrap();
        let items = listed(dir.path(), &[("a.part1.rar", b"12345"), ("a.part2.rar", b"678"), ("a.part3.rar", b"9012345")]);
        let all = parts::parts(&items[0], &items);
        assert!(!parts::check(&all).is_empty());
        let cancelled = AtomicBool::new(false);
        assert_eq!(all_problems(&all, parts::check(&all), &Tested { files: 3, ..Default::default() }, watch(&cancelled)).unwrap(), []);
    }

    #[test]
    fn vielleicht_nur_das_passwort_ist_kein_sicherer_schaden() {
        let dir = tempfile::tempdir().unwrap();
        let items = listed(dir.path(), &[("a.zip", b"PK")]);
        let all = parts::parts(&items[0], &items);
        let t = Tested { files: 1, ranges: vec![(1, u32::MAX)], doubt: true, ..Default::default() };
        let cancelled = AtomicBool::new(false);
        let found = all_problems(&all, Vec::new(), &t, watch(&cancelled)).unwrap();
        assert_eq!(found.iter().map(|p| p.kind).collect::<Vec<_>>(), [Kind::Suspect]);
    }

    #[test]
    fn entpackt_wird_ab_dem_ersten_teil() {
        let dir = tempfile::tempdir().unwrap();
        let items = listed(dir.path(), &[("a.part1.rar", b"123"), ("a.part2.rar", b"4"), ("b.zip", b"PK")]);
        let of = |i: usize| first(&parts::parts(&items[i], &items), &items[i]);
        assert_eq!(of(1), Path::new(&items[0].path));
        assert_eq!(of(2), Path::new(&items[2].path));
        std::fs::remove_file(&items[0].path).unwrap();
        assert_eq!(of(1), Path::new(&items[1].path));
    }
}
