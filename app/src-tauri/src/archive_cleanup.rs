//! Archivteile nach dem Entpacken wegraeumen. Weg kommt nur, was seit dem Start nachweislich
//! unveraendert ist und als fertiger Eintrag in der Liste steht. Im Zweifel bleibt alles liegen.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use velo_core::{FileMode, Item, Manager, State};

use crate::archive_parts::{self as parts, Part};
use crate::waiting::blocking;
use crate::{Res, err, logbook};

pub type Trash = Arc<dyn Fn(&[PathBuf]) -> Vec<Result<(), String>> + Send + Sync>;

const GONE: &str = "Der Zielordner ist verschwunden. Die Archivteile liegen noch da.";

/// Nummer, Anlage und Ende: Die Nummer allein vergibt die Datenbank neu.
type Entry = (i64, i64, Option<i64>);

#[derive(Clone, Debug, PartialEq)]
struct Piece {
    path: PathBuf,
    /// Groesse und Aenderungsdatum. `None`: keine gewoehnliche Datei
    file: Option<(u64, SystemTime)>,
    entry: Option<Entry>,
}

/// Die Teile, wie sie vor dem Entpacken waren
#[derive(Clone, Debug, PartialEq)]
pub struct Before {
    pieces: Vec<Piece>,
    /// Was laut Archiv im Zielordner liegen muss: Pfad darin und Groesse
    pub content: Vec<(PathBuf, u64)>,
    /// Deshalb bleibt alles liegen
    pub doubt: Option<&'static str>,
}

fn stat(path: &Path) -> Option<(u64, SystemTime)> {
    let m = path.symlink_metadata().ok().filter(|m| m.is_file())?;
    Some((m.len(), m.modified().ok()?))
}

fn gone(path: &Path) -> bool {
    matches!(path.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound)
}

/// Der fertige Eintrag zu dieser Datei. Gehoeren mehrere dazu, gilt keiner.
fn entry_of<'a>(path: &Path, items: &'a [Item]) -> Option<&'a Item> {
    let mut same = items.iter().filter(|i| parts::path_key(Path::new(&i.path)) == parts::path_key(path));
    same.next().filter(|i| i.state == State::Done && same.next().is_none())
}

fn identity(i: &Item) -> Entry {
    (i.id, i.created_at, i.finished_at)
}

impl Before {
    pub fn look(all: &[Part], items: &[Item]) -> Self {
        let piece = |p: &Part| Piece {
            path: p.path.clone(),
            file: stat(&p.path),
            entry: entry_of(&p.path, items).filter(|i| p.id() == Some(i.id)).map(identity),
        };
        let doubt = (!parts::in_step(all)).then_some("die Teile sind verschieden benannt");
        Self { pieces: all.iter().map(piece).collect(), content: Vec::new(), doubt }
    }

    /// Meldung ueber alles, was noch daliegt
    pub fn note(&self) -> Option<String> {
        match self.pieces.iter().filter(|p| p.file.is_some() && !gone(&p.path)).count() {
            0 => None,
            1 => Some("1 Archivteil blieb liegen.".into()),
            n => Some(format!("{n} Archivteile blieben liegen.")),
        }
    }
}

/// Alle Dateien im Ordner. Etwas anderes als Dateien und Ordner legt Velo dort nie an.
fn files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let (mut found, mut open) = (Vec::new(), vec![folder.to_path_buf()]);
    while let Some(dir) = open.pop() {
        for e in dir.read_dir()? {
            let e = e?;
            let kind = e.file_type()?;
            if kind.is_dir() {
                open.push(e.path());
            } else if kind.is_file() {
                found.push(e.path());
            } else {
                return Err(ErrorKind::Unsupported.into());
            }
        }
    }
    Ok(found)
}

/// Wartet, bis die Datei wirklich auf der Platte steht. Windows verlangt dafuer Schreibrechte.
fn secure(path: &Path) -> io::Result<()> {
    let sync = || fs::File::options().write(true).open(path)?.sync_all();
    let old = path.metadata()?.permissions();
    if !old.readonly() {
        return sync();
    }
    let mut free = old.clone();
    // Wird gleich wieder geschuetzt
    #[expect(clippy::permissions_set_readonly_false)]
    free.set_readonly(false);
    fs::set_permissions(path, free)?;
    let done = sync();
    let back = fs::set_permissions(path, old);
    done.and(back)
}

/// Ist das Entpackte vollstaendig und sicher genug, um das Archiv wegzuwerfen? `Err`: Es ist verschwunden.
fn safe(folder: &Path, mode: FileMode, before: &Before) -> Res<bool> {
    let look = || match files(folder) {
        Err(_) if gone(folder) => Err(GONE.to_string()),
        other => Ok(other),
    };
    let found = match look()? {
        Ok(found) => found,
        Err(e) => {
            logbook::error("Entpacken", format!("Archivteile bleiben liegen, Zielordner nicht lesbar: {e}"));
            return Ok(false);
        }
    };
    // 7-Zip meldete Erfolg, aber etwa ein Virenscanner kann gleich danach etwas weggenommen haben
    let complete = || before.content.iter().all(|(path, size)| stat(&folder.join(path)).is_some_and(|(n, _)| n == *size));
    let doubt = before.doubt.or(found.is_empty().then_some("nichts entpackt"));
    if let Some(doubt) = doubt.or_else(|| (!complete()).then_some("Entpacktes ist nicht vollstaendig da")) {
        logbook::error("Entpacken", format!("Archivteile bleiben liegen: {doubt}"));
        return Ok(false);
    }
    // Aus dem Papierkorb laesst sich das Archiv auch nach einem Stromausfall zurueckholen
    if mode == FileMode::Delete {
        if let Err(e) = found.iter().try_for_each(|f| secure(f)) {
            logbook::error("Entpacken", format!("Archivteile bleiben liegen, Entpacktes nicht gesichert: {e}"));
            return Ok(false);
        }
        // Das kann Minuten dauern
        if !look()?.is_ok_and(|now| now.len() >= found.len()) || !complete() {
            logbook::error("Entpacken", "Archivteile bleiben liegen, Entpacktes fehlt inzwischen");
            return Ok(false);
        }
    }
    Ok(true)
}

/// Raeumt nach der Einstellung auf und liefert, was der Nutzer wissen muss. Fehler: Das Entpackte ist weg.
pub async fn clean(mgr: Manager, trash: Trash, folder: PathBuf, before: Before) -> Res<Option<String>> {
    let mode = mgr.settings().after_unpack;
    if mode == FileMode::Keep {
        return Ok(None);
    }
    let (m, b) = (mgr.clone(), before.clone());
    // Nicht ueber `Manager::remove_items`: Das hielte die Downloads an, solange Windows nachfragt
    let done = blocking(move || {
        Ok::<_, String>(if safe(&folder, mode, &b)? { dispose(&m, &trash, mode, &b) } else { Vec::new() })
    })
    .await
    .unwrap_or_else(|e| {
        logbook::error("Entpacken", format!("Aufraeumen abgestuerzt: {e}"));
        Ok(Vec::new())
    })?;
    forget(&mgr, &done).await;
    blocking(move || before.note()).await
}

/// Entfernt die unveraenderten Teile und liefert, welche davon wirklich weg sind.
fn dispose(mgr: &Manager, trash: &Trash, mode: FileMode, before: &Before) -> Vec<(PathBuf, Entry)> {
    let items = match mgr.list() {
        Ok(items) => items,
        Err(e) => {
            logbook::error("Entpacken", format!("Archivteile bleiben liegen: {e}"));
            return Vec::new();
        }
    };
    let same = |p: &Piece| p.file.is_some() && stat(&p.path) == p.file;
    let listed = |p: &Piece| p.entry.is_some() && entry_of(&p.path, &items).map(identity) == p.entry;
    let (go, stay): (Vec<&Piece>, Vec<&Piece>) = before.pieces.iter().partition(|p| listed(p) && same(p));
    if !stay.is_empty() {
        logbook::error("Entpacken", format!("{} Archivteile ohne passenden Eintrag oder veraendert", stay.len()));
    }
    let results = match mode {
        FileMode::Trash if !go.is_empty() => trash(&go.iter().map(|p| p.path.clone()).collect::<Vec<_>>()),
        FileMode::Delete => {
            // Direkt davor noch einmal nachsehen
            let delete = |p: &&Piece| if same(p) { fs::remove_file(&p.path).map_err(err) } else { Err("veraendert".into()) };
            go.iter().map(delete).collect()
        }
        _ => Vec::new(),
    };
    for e in results.iter().filter_map(|r| r.as_ref().err()) {
        logbook::error("Entpacken", format!("Archivteil nicht entfernt: {e}"));
    }
    go.into_iter().filter(|p| gone(&p.path)).filter_map(|p| Some((p.path.clone(), p.entry?))).collect()
}

/// Nimmt die Eintraege verschwundener Dateien aus der Liste, sofern sie noch dieselben sind: Waehrend
/// Windows nachfragt, kann der Nutzer sie entfernt und ihre Nummer ein neuer Download bekommen haben.
async fn forget(mgr: &Manager, done: &[(PathBuf, Entry)]) {
    if done.is_empty() {
        return;
    }
    let (m, wanted) = (mgr.clone(), done.to_vec());
    let still = blocking(move || {
        let items = m.list().map_err(err)?;
        let same = |(path, entry): &(PathBuf, Entry)| gone(path) && entry_of(path, &items).map(identity) == Some(*entry);
        Ok::<Vec<i64>, String>(wanted.iter().filter(|w| same(w)).map(|(_, (id, ..))| *id).collect())
    });
    let removed = match still.await.flatten() {
        Ok(ids) if ids.is_empty() => return,
        Ok(ids) => mgr.remove_items(&ids, FileMode::Delete).await.map_err(err),
        Err(e) => Err(e),
    };
    if let Err(e) = removed {
        logbook::error("Entpacken", format!("Eintraege aufgeraeumter Archive bleiben stehen: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive_queue::tests::manager;
    use std::sync::Mutex;

    /// Ordner mit einem dreiteiligen Archiv und dem, was daraus entpackt wurde
    struct Case {
        dir: tempfile::TempDir,
        mgr: Manager,
        /// Die Liste vor dem Entpacken
        items: Vec<Item>,
    }

    const PARTS: [&str; 3] = ["a.part1.rar", "a.part2.rar", "a.part3.rar"];

    impl Case {
        async fn new(mode: FileMode, files: &[(&str, State)]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let paths: Vec<PathBuf> = files.iter().map(|(n, _)| dir.path().join(n)).collect();
            for p in &paths {
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, format!("Inhalt von {}", p.display())).unwrap();
            }
            let rows: Vec<_> = paths.iter().zip(files).map(|(p, (_, s))| (p.as_path(), *s)).collect();
            let mgr = manager(&rows);
            mgr.set_settings(velo_core::Settings { after_unpack: mode, ..mgr.settings() }).await.unwrap();
            let mut items = mgr.list().unwrap();
            items.sort_by_key(|i| i.id);
            let case = Self { dir, mgr, items };
            fs::create_dir_all(case.path("fertig/tief")).unwrap();
            fs::write(case.path("fertig/tief/film.txt"), "Film").unwrap();
            fs::write(case.path("fertig/leer.txt"), "").unwrap();
            case
        }

        async fn three(mode: FileMode) -> Self {
            Self::new(mode, &PARTS.map(|n| (n, State::Done))).await
        }

        fn path(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        fn before(&self) -> Before {
            Before::look(&parts::parts(&self.items[0], &self.items), &self.items)
        }

        async fn clean(&self, before: Before) -> Res<Option<String>> {
            // Statt des Papierkorbs
            let trash = |all: &[PathBuf]| all.iter().map(|p| fs::remove_file(p).map_err(|e| e.to_string())).collect();
            self.clean_with(Arc::new(trash), before).await
        }

        async fn clean_with(&self, trash: Trash, before: Before) -> Res<Option<String>> {
            clean(self.mgr.clone(), trash, self.path("fertig"), before).await
        }

        /// Welche dieser Dateien noch da sind
        fn files(&self, names: &[&str]) -> Vec<bool> {
            names.iter().map(|n| self.path(n).exists()).collect()
        }

        fn ids(&self) -> Vec<i64> {
            let mut ids: Vec<i64> = self.mgr.list().unwrap().iter().map(|i| i.id).collect();
            ids.sort();
            ids
        }

        fn all_there(&self) {
            assert_eq!((self.files(&PARTS), self.ids()), (vec![true; 3], vec![1, 2, 3]));
        }
    }

    fn left(n: usize) -> Res<Option<String>> {
        Ok(Some(if n == 1 { "1 Archivteil blieb liegen.".into() } else { format!("{n} Archivteile blieben liegen.") }))
    }

    #[tokio::test]
    async fn raeumt_nur_auf_wunsch_auf_und_dann_dateien_und_eintraege() {
        let c = Case::three(FileMode::Keep).await;
        assert_eq!(c.clean(c.before()).await, Ok(None));
        c.all_there();
        for mode in [FileMode::Delete, FileMode::Trash] {
            let c = Case::three(mode).await;
            assert_eq!(c.clean(c.before()).await, Ok(None));
            assert_eq!((c.files(&PARTS), c.ids()), (vec![false; 3], vec![]), "{mode:?}");
            assert_eq!(fs::read(c.path("fertig/tief/film.txt")).unwrap(), b"Film");
        }
    }

    #[tokio::test]
    async fn fremdes_bleibt_liegen() {
        for mode in [FileMode::Delete, FileMode::Trash] {
            let done = |n| (n, State::Done);
            let c = Case::new(mode, &[done("a.part1.rar"), done("anderswo/a.part1.rar"), done("anderswo/a.part2.rar"), done("b.zip")]).await;
            // Liegt nur auf der Platte
            fs::write(c.path("a.part2.rar"), "fremd").unwrap();
            assert_eq!(c.clean(c.before()).await, left(1));
            assert_eq!(c.files(&["a.part1.rar", "a.part2.rar"]), [false, true]);
            assert_eq!(c.files(&["anderswo/a.part1.rar", "anderswo/a.part2.rar", "b.zip"]), [true; 3]);
            assert_eq!(c.ids(), [2, 3, 4]);
        }
    }

    #[tokio::test]
    async fn seit_dem_start_veraendertes_bleibt_liegen() {
        for mode in [FileMode::Delete, FileMode::Trash] {
            // Gleich gross, aber neu geschrieben
            let c = Case::three(mode).await;
            let before = c.before();
            let later = SystemTime::now() + std::time::Duration::from_secs(5);
            fs::File::options().write(true).open(c.path(PARTS[1])).unwrap().set_modified(later).unwrap();
            fs::write(c.path(PARTS[2]), "x").unwrap();
            assert_eq!(c.clean(before).await, left(2));
            assert_eq!((c.files(&PARTS), c.ids()), (vec![false, true, true], vec![2, 3]));

            // Eintrag 2 laedt inzwischen neu, unter Nummer 3 steht ein anderer Download
            let mut c = Case::new(mode, &[(PARTS[0], State::Done), (PARTS[1], State::Paused), (PARTS[2], State::Done)]).await;
            c.items[1].state = State::Done;
            c.items[2].created_at -= 9;
            assert_eq!(c.clean(c.before()).await, left(2));
            assert_eq!((c.files(&PARTS), c.ids()), (vec![false, true, true], vec![2, 3]));

            // Fertig, aber zu einer anderen Zeit
            let mut c = Case::three(mode).await;
            c.items[1].finished_at = Some(1);
            assert_eq!(c.clean(c.before()).await, left(1));
            assert_eq!((c.files(&PARTS), c.ids()), (vec![false, true, false], vec![2]));

            // Der Eintrag zeigt inzwischen woandershin
            let mut c = Case::new(mode, &[(PARTS[0], State::Done), ("neu/a.part2.rar", State::Done)]).await;
            fs::write(c.path(PARTS[1]), "alt").unwrap();
            c.items[1].path = c.path(PARTS[1]).to_string_lossy().into_owned();
            assert_eq!(c.clean(c.before()).await, left(1));
            assert_eq!((c.files(&[PARTS[0], PARTS[1], "neu/a.part2.rar"]), c.ids()), (vec![false, true, true], vec![2]));
        }
    }

    #[tokio::test]
    async fn zwei_eintraege_auf_dieselbe_datei_bleiben() {
        let c = Case::new(FileMode::Delete, &[(PARTS[0], State::Done), (PARTS[1], State::Done), ("A.PART2.RAR", State::Done)]).await;
        let mut before = c.before();
        assert_eq!(before.pieces[1].entry, None);
        // Der zweite kam erst waehrend des Entpackens dazu
        before.pieces[1].entry = Some(identity(&c.items[1]));
        assert_eq!(c.clean(before).await, left(1));
        assert_eq!((c.files(&PARTS[..2]), c.ids()), (vec![false, true], vec![2, 3]));
    }

    #[tokio::test]
    async fn verschieden_benannte_teile_bleiben_alle() {
        let c = Case::new(FileMode::Delete, &[(PARTS[0], State::Done), ("a.part02.rar", State::Done)]).await;
        assert_eq!(c.clean(c.before()).await, left(2));
        assert_eq!((c.files(&[PARTS[0], "a.part02.rar"]), c.ids()), (vec![true; 2], vec![1, 2]));
    }

    #[tokio::test]
    async fn mit_zweifeln_oder_ohne_entpacktes_bleibt_alles() {
        for mode in [FileMode::Delete, FileMode::Trash] {
            let c = Case::three(mode).await;
            let doubt = Before { doubt: Some("trotz Problemen entpackt"), ..c.before() };
            assert_eq!(c.clean(doubt).await, left(3));
            c.all_there();

            // Leere Ordner zaehlen nicht als Inhalt
            fs::remove_file(c.path("fertig/tief/film.txt")).unwrap();
            fs::remove_file(c.path("fertig/leer.txt")).unwrap();
            assert_eq!(c.clean(c.before()).await, left(3));
            c.all_there();

            fs::remove_dir_all(c.path("fertig")).unwrap();
            assert_eq!(c.clean(c.before()).await, Err(GONE.into()));
            c.all_there();
        }
    }

    /// Etwa weil ein Virenscanner gleich nach dem Entpacken eine Datei wegnimmt
    #[tokio::test]
    async fn fehlt_etwas_vom_entpackten_bleibt_alles() {
        for mode in [FileMode::Delete, FileMode::Trash] {
            let c = Case::three(mode).await;
            let content = |film, name: &str| vec![(PathBuf::from("tief\\film.txt"), film), (name.into(), 0)];
            for wrong in [content(4, "setup.exe"), content(5, "leer.txt")] {
                assert_eq!(c.clean(Before { content: wrong, ..c.before() }).await, left(3), "{mode:?}");
                c.all_there();
            }
            // Selbst dazugelegtes stoert nicht
            fs::write(c.path("fertig/notiz.txt"), "x").unwrap();
            assert_eq!(c.clean(Before { content: content(4, "leer.txt"), ..c.before() }).await, Ok(None));
            assert_eq!((c.files(&PARTS), c.ids()), (vec![false; 3], vec![]), "{mode:?}");
        }
    }

    #[tokio::test]
    async fn was_der_papierkorb_ablehnt_behaelt_seinen_eintrag() {
        let c = Case::three(FileMode::Trash).await;
        let given = Arc::new(Mutex::new(Vec::new()));
        let g = given.clone();
        let trash: Trash = Arc::new(move |all| {
            g.lock().unwrap().extend_from_slice(all);
            fs::remove_file(&all[0]).unwrap();
            fs::remove_file(&all[2]).unwrap();
            vec![Ok(()), Err("abgebrochen".into()), Ok(())]
        });
        assert_eq!(c.clean_with(trash, c.before()).await, left(1));
        assert_eq!((c.files(&PARTS), c.ids()), (vec![false, true, false], vec![2]));
        assert_eq!(*given.lock().unwrap(), PARTS.map(|n| c.path(n)));

        // Meldet Erfolg, die Datei liegt aber noch da
        let c = Case::three(FileMode::Trash).await;
        assert_eq!(c.clean_with(Arc::new(|all| vec![Ok(()); all.len()]), c.before()).await, left(3));
        c.all_there();
    }

    /// Waehrend Windows nachfragt, nimmt der Nutzer den Eintrag heraus, und seine Nummer geht an
    /// einen neuen Download.
    #[tokio::test]
    async fn neu_vergebene_nummer_nach_dem_papierkorb_bleibt() {
        let c = Case::three(FileMode::Trash).await;
        let mut before = c.before();
        let e = before.pieces[2].entry.as_mut().unwrap();
        let (old, new) = (Item { created_at: e.1 - 9, ..c.items[2].clone() }, c.items[2].clone());
        e.1 -= 9;
        // Der Papierkorb hat die alte Datei schon genommen
        let done: Vec<PathBuf> = vec![c.path(PARTS[2])];
        fs::remove_file(&done[0]).unwrap();
        let entries = [(done[0].clone(), identity(&old))];
        forget(&c.mgr, &entries).await;
        assert_eq!(c.ids(), [1, 2, 3]);
        // Zum Vergleich: der richtige geht
        forget(&c.mgr, &[(done[0].clone(), identity(&new))]).await;
        assert_eq!(c.ids(), [1, 2]);
        // Liegt an derselben Stelle wieder etwas, bleibt beides
        forget(&c.mgr, &[(c.path(PARTS[1]), identity(&c.items[1]))]).await;
        assert_eq!((c.ids(), c.files(&PARTS[..2])), (vec![1, 2], vec![true; 2]));
    }

    #[tokio::test]
    async fn schreibgeschuetztes_wird_gesichert_und_bleibt_geschuetzt() {
        let c = Case::three(FileMode::Delete).await;
        let file = c.path("fertig/tief/film.txt");
        let mut p = file.metadata().unwrap().permissions();
        p.set_readonly(true);
        fs::set_permissions(&file, p.clone()).unwrap();
        assert_eq!(c.clean(c.before()).await, Ok(None));
        assert_eq!(c.files(&PARTS), [false; 3]);
        assert!(file.metadata().unwrap().permissions().readonly());
        assert_eq!(fs::read(&file).unwrap(), b"Film");
        // Sonst laesst sich der Testordner nicht loeschen
        #[expect(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        fs::set_permissions(&file, p).unwrap();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn nicht_gesichertes_laesst_beim_loeschen_alles_liegen() {
        use std::os::windows::fs::OpenOptionsExt;
        let c = Case::three(FileMode::Delete).await;
        let file = c.path("fertig/tief/film.txt");
        let mut p = file.metadata().unwrap().permissions();
        p.set_readonly(true);
        fs::set_permissions(&file, p).unwrap();
        let open = fs::File::options().read(true).share_mode(1).open(&file).unwrap();
        assert_eq!(c.clean(c.before()).await, left(3));
        c.all_there();
        assert!(file.metadata().unwrap().permissions().readonly(), "auch dann wieder geschuetzt");
        drop(open);
        let mut p = file.metadata().unwrap().permissions();
        #[expect(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        fs::set_permissions(&file, p).unwrap();
        // Ein gesperrter Archivteil haelt die anderen nicht auf
        let open = fs::File::options().read(true).share_mode(1).open(c.path(PARTS[0])).unwrap();
        assert_eq!(c.clean(c.before()).await, left(1));
        assert_eq!((c.files(&PARTS), c.ids()), (vec![true, false, false], vec![1]));
        drop(open);
    }
}
