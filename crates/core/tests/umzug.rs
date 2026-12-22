//! Verschieben und Umbenennen: Nie geht eine Datei verloren, egal was dazwischenkommt.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use velo_core::{AddOptions, Added, FileMode, Item, Manager, Moved, Settings};
use velo_store::{State, Store};
use velo_testserver::{Config, TestServer, expected_sha256, sha256_file, spawn};

const MB: u64 = 1 << 20;

fn open(dir: &Path) -> Manager {
    let s = Settings { max_parallel: 4, auto_parallel: false, connections: 2, ..Settings::new(dir.join("laden")) };
    Manager::open(&dir.join("velo.db"), s).unwrap()
}

fn start() -> AddOptions {
    AddOptions { start: true, ..Default::default() }
}

async fn warte(m: &Manager, id: i64, pred: impl Fn(State, u64) -> bool) {
    for _ in 0..3000 {
        if m.tick(false).into_iter().any(|t| t.id == id && pred(t.state, t.done)) {
            return;
        }
        let it = m.get(id).unwrap();
        if pred(it.state, it.done) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("Download {id} steht bei {:?}", m.get(id).unwrap());
}

async fn fertig(m: &Manager, id: i64) -> Item {
    warte(m, id, |s, _| s == State::Done).await;
    m.get(id).unwrap()
}

async fn langsam(size: u64) -> TestServer {
    let mut cfg = Config::new(size);
    cfg.throttle_bps = Some(2 * MB);
    spawn(cfg).await
}

/// Alle Dateien unterhalb von `dir`, ohne die Datenbank
fn dateien(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() {
            out.extend(dateien(&e.path()));
        } else if !e.file_name().to_string_lossy().starts_with("velo.db") {
            out.push(e.path());
        }
    }
    out
}

fn ziel(dir: &Path) -> PathBuf {
    let z = dir.join("ziel");
    std::fs::create_dir_all(&z).unwrap();
    z
}

fn einer(r: Vec<Moved>) -> Moved {
    assert_eq!(r.len(), 1);
    r.into_iter().next().unwrap()
}

/// Laedt etwas und haelt dann an.
async fn angefangen(m: &Manager, url: &str) -> Item {
    let it = m.add(url, start()).await.unwrap();
    m.fill_slots().await;
    warte(m, it.id, |_, done| done > MB).await;
    m.pause(it.id).await.unwrap();
    m.get(it.id).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn fertige_datei_zieht_um_und_ihr_vermerk_auch() {
    for kopieren in [false, true] {
        let srv = spawn(Config::new(9 * MB + 3)).await;
        let dir = tempfile::tempdir().unwrap();
        let m = open(dir.path());
        m.set_move_probe(kopieren, |_| {});
        let it = m.add(&srv.url("/file"), start()).await.unwrap();
        m.fill_slots().await;
        let it = fertig(&m, it.id).await;
        let alt = format!("fertig:{}", it.path.to_lowercase());
        m.set_note(&alt, Some("9437187\n\n")).unwrap();
        let zeit = std::fs::metadata(&it.path).unwrap().modified().unwrap();

        // Am Ziel liegt schon eine andere Datei gleichen Namens
        let z = ziel(dir.path());
        std::fs::write(z.join("file"), b"fremd").unwrap();
        let r = einer(m.move_items(&[it.id], &z).await);
        assert_eq!(r.error, None);
        let neu = m.get(it.id).unwrap();
        assert_eq!((neu.path.as_str(), neu.state), (r.path.as_str(), State::Done));
        assert_eq!(Path::new(&r.path), z.join("file (1)"));
        assert_eq!(sha256_file(Path::new(&r.path)), expected_sha256(9 * MB + 3));
        assert_eq!(std::fs::metadata(&r.path).unwrap().modified().unwrap(), zeit);
        assert_eq!(std::fs::read(z.join("file")).unwrap(), b"fremd");
        assert_eq!(dateien(dir.path()).len(), 2, "{:?}", dateien(dir.path()));
        assert_eq!(m.note(&alt).unwrap(), None);
        assert!(m.note(&format!("fertig:{}", r.path.to_lowercase())).unwrap().is_some());
        assert_eq!(m.note(&format!("umzug:{}", it.id)).unwrap(), None);
        assert!(m.moves().is_empty());
        // Derselbe Ordner: nichts zu tun
        assert_eq!(einer(m.move_items(&[it.id], &z).await), Moved { id: it.id, path: r.path.clone(), error: None });
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn archivteile_behalten_ihren_namen_oder_bleiben_liegen() {
    let mut cfg = Config::new(MB);
    cfg.filename = Some("Film.part01.rar".into());
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    fertig(&m, it.id).await;
    let z = ziel(dir.path());
    std::fs::write(z.join("Film.part01.rar"), b"fremd").unwrap();
    let r = einer(m.move_items(&[it.id], &z).await);
    assert_eq!(r.error.as_deref(), Some("„Film.part01.rar“ liegt dort schon."));
    assert_eq!(r.path, it.path);
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(MB));
    assert_eq!(std::fs::read(z.join("Film.part01.rar")).unwrap(), b"fremd");
    assert_eq!(dateien(&z).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn angefangenes_zieht_um_und_laedt_weiter() {
    for kopieren in [false, true] {
        let size = 40 * MB;
        let srv = langsam(size).await;
        let dir = tempfile::tempdir().unwrap();
        let m = open(dir.path());
        let it = angefangen(&m, &srv.url("/file")).await;
        let bloecke = Arc::new(AtomicUsize::new(0));
        let b = bloecke.clone();
        m.set_move_probe(kopieren, move |s| {
            b.fetch_add((s == "block") as usize, SeqCst);
        });
        let z = ziel(dir.path());
        let r = einer(m.move_items(&[it.id], &z).await);
        assert_eq!(r.error, None);
        assert!(bloecke.load(SeqCst) < 8, "Luecken werden nicht kopiert");
        let nach = m.get(it.id).unwrap();
        assert_eq!((nach.state, nach.done), (State::Paused, it.done));
        assert!(dateien(&dir.path().join("laden")).is_empty());

        srv.set(Config::new(size));
        let vorher = srv.stats.bytes_sent.load(SeqCst);
        m.resume(it.id).await.unwrap();
        let ende = fertig(&m, it.id).await;
        assert_eq!(Path::new(&ende.path), z.join("file"));
        assert_eq!(sha256_file(Path::new(&ende.path)), expected_sha256(size));
        assert!(srv.stats.bytes_sent.load(SeqCst) - vorher < size, "Geladenes zaehlt weiter");
        assert_eq!(dateien(dir.path()).len(), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn laufendes_haelt_kurz_an_und_laeuft_am_neuen_ort_weiter() {
    let size = 12 * MB;
    let srv = langsam(size).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    m.set_move_probe(true, |_| {});
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    warte(&m, it.id, |_, done| done > MB).await;
    let z = ziel(dir.path());
    let r = einer(m.move_items(&[it.id], &z).await);
    assert_eq!(r.error, None);
    assert!(matches!(m.get(it.id).unwrap().state, State::Queued | State::Running));
    srv.set(Config::new(size));
    let ende = fertig(&m, it.id).await;
    assert_eq!(sha256_file(Path::new(&ende.path)), expected_sha256(size));
    assert_eq!(dateien(dir.path()), [z.join("file")]);
}

/// Ein Start, der noch auf den Server wartet, kennt nur den alten Pfad.
#[tokio::test(flavor = "multi_thread")]
async fn umzug_waehrend_eines_starts() {
    let srv = spawn(Config::new(3 * MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let z = ziel(dir.path());
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    let r = einer(m.move_items(&[it.id], &z).await);
    assert_eq!(r.error, None);
    let ende = fertig(&m, it.id).await;
    assert_eq!(Path::new(&ende.path).parent(), Some(z.as_path()));
    assert_eq!(sha256_file(Path::new(&ende.path)), expected_sha256(3 * MB));
    assert_eq!(dateien(dir.path()).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn ohne_fortsetzen_laedt_der_download_ungestoert_weiter() {
    // Gross genug: Ist der Download schon fertig, darf er umziehen
    let mut cfg = Config::new(16 * MB);
    cfg.ranges = false;
    cfg.throttle_bps = Some(2 * MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    warte(&m, it.id, |_, done| done > MB).await;
    let r = einer(m.move_items(&[it.id], &ziel(dir.path())).await);
    assert!(r.error.unwrap().starts_with("Der Server kann nicht fortsetzen."));
    let ende = fertig(&m, it.id).await;
    assert_eq!(ende.path, it.path);
    assert_eq!(srv.stats.requests.load(SeqCst), 3, "Anlegen, Start und genau ein Download");
}

/// Bleibt beim ersten Block stehen, bis der Test ihn freigibt.
fn anhalten(m: &Manager) -> (tokio::sync::mpsc::UnboundedReceiver<()>, std::sync::mpsc::Sender<()>) {
    let (da, warten) = tokio::sync::mpsc::unbounded_channel();
    let (los, frei) = std::sync::mpsc::channel::<()>();
    let frei = Mutex::new(Some(frei));
    m.set_move_probe(true, move |s| {
        if s == "block"
            && let Some(frei) = frei.lock().unwrap().take()
        {
            let _ = da.send(());
            let _ = frei.recv();
        }
    });
    (warten, los)
}

#[tokio::test(flavor = "multi_thread")]
async fn abbrechen_laesst_alles_beim_alten() {
    let srv = spawn(Config::new(9 * MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let a = m.add(&srv.url("/file"), start()).await.unwrap();
    let b = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    fertig(&m, a.id).await;
    fertig(&m, b.id).await;
    let (mut da, los) = anhalten(&m);
    let z = ziel(dir.path());
    let (m2, z2, ids) = (m.clone(), z.clone(), [a.id, b.id]);
    let umzug = tokio::spawn(async move { m2.move_items(&ids, &z2).await });
    da.recv().await;
    let stand = m.moves();
    assert_eq!(stand.iter().map(|s| (s.id, s.active, s.total)).collect::<Vec<_>>(), [(a.id, true, 9 * MB), (b.id, false, 0)]);
    // Waehrenddessen fasst niemand sonst die Datei an
    assert_eq!(m.redownload_items(&[a.id]).await.unwrap_err().to_string(), "Die Datei wird gerade verschoben.");
    assert!(einer(m.move_items(&[a.id], &z).await).error.is_some());
    m.cancel_move(&[a.id, b.id]);
    drop(los);
    for r in umzug.await.unwrap() {
        assert_eq!(r.error.as_deref(), Some("Abgebrochen"));
        assert_eq!(sha256_file(Path::new(&r.path)), expected_sha256(9 * MB));
    }
    assert!(dateien(&z).is_empty());
    assert!(m.moves().is_empty());
    assert_eq!(m.get(a.id).unwrap().path, a.path);
}

#[tokio::test(flavor = "multi_thread")]
async fn entfernen_und_pausieren_waehrend_des_umzugs() {
    let srv = langsam(30 * MB).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let z = ziel(dir.path());
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    warte(&m, it.id, |_, done| done > MB).await;
    let (mut da, los) = anhalten(&m);
    let (m2, z2) = (m.clone(), z.clone());
    let umzug = tokio::spawn(async move { m2.move_items(&[it.id], &z2).await });
    da.recv().await;
    // Startet nicht, solange die Dateien unterwegs sind
    m.fill_slots().await;
    assert_eq!(m.get(it.id).unwrap().state, State::Queued);
    // Pause wartet nicht auf den Umzug
    tokio::time::timeout(Duration::from_secs(5), m.pause(it.id)).await.unwrap().unwrap();
    drop(los);
    assert_eq!(einer(umzug.await.unwrap()).error, None);
    m.fill_slots().await;
    assert_eq!(m.get(it.id).unwrap().state, State::Paused);

    // Entfernen bricht den Umzug ab und raeumt beide Orte auf
    let (mut da, los) = anhalten(&m);
    let (m2, zurueck) = (m.clone(), dir.path().join("laden"));
    let umzug = tokio::spawn(async move { m2.move_items(&[it.id], &zurueck).await });
    da.recv().await;
    let m2 = m.clone();
    let weg = tokio::spawn(async move { m2.remove_items(&[it.id], FileMode::Keep).await.unwrap() });
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(los);
    assert_eq!(weg.await.unwrap().removed, [it.id]);
    assert!(einer(umzug.await.unwrap()).error.is_some());
    assert!(dateien(dir.path()).is_empty(), "{:?}", dateien(dir.path()));
}

/// Absturz nach jedem Schritt, mit fertigen und angefangenen Dateien, beim Umbenennen und Kopieren.
#[tokio::test(flavor = "multi_thread")]
async fn nach_jedem_absturz_ist_die_datei_vollstaendig_da() {
    let size = 12 * MB;
    for ganz in [true, false] {
        for kopieren in [false, true] {
            for schritt in ["vermerkt", "block", "umgezogen", "gespeichert"] {
                if !kopieren && schritt == "block" {
                    continue;
                }
                let fall = format!("fertig={ganz} kopieren={kopieren} {schritt}");
                let srv = if ganz { spawn(Config::new(size)).await } else { langsam(size).await };
                let dir = tempfile::tempdir().unwrap();
                let m = open(dir.path());
                let id = if ganz {
                    let it = m.add(&srv.url("/file"), start()).await.unwrap();
                    m.fill_slots().await;
                    fertig(&m, it.id).await.id
                } else {
                    angefangen(&m, &srv.url("/file")).await.id
                };
                let z = ziel(dir.path());
                m.set_move_probe(kopieren, move |s| assert_ne!(s, schritt, "Absturz"));
                assert!(einer(m.move_items(&[id], &z).await).error.is_some(), "{fall}");
                drop(m);

                let m = open(dir.path());
                assert_eq!(m.missing_files().unwrap(), [] as [i64; 0], "{fall}");
                m.fill_slots().await;
                assert_eq!(m.note(&format!("umzug:{id}")).unwrap(), None, "{fall}");
                let it = m.get(id).unwrap();
                if !ganz {
                    assert!(it.done > MB, "{fall}");
                    let vorher = srv.stats.bytes_sent.load(SeqCst);
                    srv.set(Config::new(size));
                    m.resume(id).await.unwrap();
                    fertig(&m, id).await;
                    assert!(srv.stats.bytes_sent.load(SeqCst) - vorher < size, "{fall}: von vorn geladen");
                }
                let it = m.get(id).unwrap();
                assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size), "{fall}");
                assert_eq!(dateien(dir.path()), [PathBuf::from(&it.path)], "{fall}");
            }
        }
    }
}

/// Die halbe Kopie laesst sich nicht entfernen, der Download wird am alten Ort fertig: Der Eintrag
/// bleibt bei der echten Datei, und der naechste Start raeumt den Rest weg.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn liegengebliebene_kopie_wird_nie_zur_datei() {
    use std::os::windows::fs::OpenOptionsExt;
    let srv = langsam(12 * MB).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = angefangen(&m, &srv.url("/file")).await;
    let z = ziel(dir.path());
    let (mut da, los) = anhalten(&m);
    let (m2, z2) = (m.clone(), z.clone());
    let umzug = tokio::spawn(async move { m2.move_items(&[it.id], &z2).await });
    da.recv().await;
    // Jeder darf mitlesen und schreiben, aber niemand loeschen
    let halter = std::fs::OpenOptions::new().read(true).share_mode(3).open(z.join("file.velo-part")).unwrap();
    m.cancel_move(&[it.id]);
    drop(los);
    assert!(einer(umzug.await.unwrap()).error.is_some());
    assert!(z.join("file.velo-part").exists());
    srv.set(Config::new(12 * MB));
    m.resume(it.id).await.unwrap();
    fertig(&m, it.id).await;
    drop((m, halter));

    let m = open(dir.path());
    m.fill_slots().await;
    assert_eq!(m.get(it.id).unwrap().path, it.path);
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(12 * MB));
    assert_eq!(dateien(dir.path()), [PathBuf::from(&it.path)]);
    assert_eq!(m.note(&format!("umzug:{}", it.id)).unwrap(), None);
}

/// Absturz mitten im Kopieren, danach verschwindet das Original: Die halbe Kopie hat zwar die volle
/// Laenge, zaehlt aber nicht als Stand.
#[tokio::test(flavor = "multi_thread")]
async fn halbe_kopie_ohne_original_laedt_von_vorn() {
    let srv = langsam(12 * MB).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = angefangen(&m, &srv.url("/file")).await;
    m.set_move_probe(true, |s| assert_ne!(s, "block", "Absturz"));
    assert!(einer(m.move_items(&[it.id], &ziel(dir.path())).await).error.is_some());
    drop(m);
    std::fs::remove_file(format!("{}.velo-part", it.path)).unwrap();
    srv.set(Config::new(12 * MB));
    let m = open(dir.path());
    m.fill_slots().await;
    m.resume(it.id).await.unwrap();
    let it = fertig(&m, it.id).await;
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(12 * MB));
    assert_eq!(dateien(dir.path()), [PathBuf::from(&it.path)]);
}

/// Laufwerksbuchstabe, den es nicht gibt
#[cfg(windows)]
fn fehlendes_laufwerk() -> PathBuf {
    let frei = ('E'..='Z').rev().find(|c| !Path::new(&format!("{c}:\\")).exists()).unwrap();
    PathBuf::from(format!("{frei}:\\weg"))
}

/// Mitten im Umzug verschwindet ein Laufwerk: Nichts wird geloescht oder von vorn geladen.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn fehlendes_laufwerk_entscheidet_nichts() {
    let srv = langsam(12 * MB).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = angefangen(&m, &srv.url("/file")).await;
    drop(m);
    let vermerk = |from: &Path, to: &Path| {
        serde_json::json!({ "from": from, "to": to, "kind": "Part", "len": 12 * MB, "time": 1 }).to_string()
    };
    let weg = fehlendes_laufwerk().join("file");
    let db = || Store::open(&dir.path().join("velo.db")).unwrap();

    // Das Ziel fehlt, das Original ist da: Es gilt
    db().set_kv(&format!("umzug:{}", it.id), &vermerk(Path::new(&it.path), &weg)).unwrap();
    let m = open(dir.path());
    m.fill_slots().await;
    assert_eq!(m.get(it.id).unwrap().path, it.path);
    assert_eq!(m.get(it.id).unwrap().done, it.done);
    drop(m);

    // Das Laufwerk mit den Daten fehlt: warten
    let z = ziel(dir.path());
    {
        let st = db();
        let row = st.get(it.id).unwrap();
        st.set_path_and_info(it.id, &weg, &row.info).unwrap();
        st.set_kv(&format!("umzug:{}", it.id), &vermerk(&weg, &z.join("file"))).unwrap();
        st.set_state(it.id, State::Queued, None).unwrap();
    }
    let anfragen = srv.stats.requests.load(SeqCst);
    let m = open(dir.path());
    m.fill_slots().await;
    let da = m.get(it.id).unwrap();
    assert_eq!((da.state, da.error.as_deref()), (State::Queued, Some("Das Laufwerk mit der Datei ist nicht erreichbar.")));
    assert_eq!(srv.stats.requests.load(SeqCst), anfragen);
    assert!(m.note(&format!("umzug:{}", it.id)).unwrap().is_some());
    assert!(einer(m.move_items(&[it.id], &z).await).error.is_some());
    assert!(m.redownload_items(&[it.id]).await.is_err());

    // Fertige auf einem fehlenden Laufwerk gelten nicht als verschwunden
    db().set_state(it.id, State::Done, None).unwrap();
    m.set_note(&format!("umzug:{}", it.id), None).unwrap();
    drop(m);
    assert_eq!(open(dir.path()).missing_files().unwrap(), [] as [i64; 0]);
}

/// Der Eintrag zeigt schon auf das neue Laufwerk, doch das ist weg: Das Original ist dann die einzige
/// erreichbare Datei und bleibt, bis die Kopie wieder zu sehen ist.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn original_bleibt_solange_das_neue_laufwerk_fehlt() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    let it = fertig(&m, it.id).await;
    drop(m);
    let zeit = std::fs::metadata(&it.path).unwrap().modified().unwrap();
    let zeit = zeit.duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64;
    let umzug = format!("umzug:{}", it.id);
    let kopie = ziel(dir.path()).join("file");
    std::fs::copy(&it.path, &kopie).unwrap();
    for (neu, original) in [(fehlendes_laufwerk().join("file"), true), (kopie, false)] {
        {
            let st = Store::open(&dir.path().join("velo.db")).unwrap();
            let info = st.get(it.id).unwrap().info;
            st.set_path_and_info(it.id, &neu, &info).unwrap();
            let v = serde_json::json!({ "from": it.path, "to": neu, "kind": "Whole", "len": MB, "time": zeit });
            st.set_kv(&umzug, &v.to_string()).unwrap();
        }
        let m = open(dir.path());
        m.fill_slots().await;
        assert_eq!(Path::new(&it.path).exists(), original);
        assert_eq!(m.note(&umzug).unwrap().is_some(), original);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn volles_oder_fehlendes_ziel_aendert_nichts() {
    let srv = spawn(Config::new(3 * MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    fertig(&m, it.id).await;
    m.set_move_probe(true, |_| {});
    m.set_free_space(|_| Some(100 * MB));
    let z = ziel(dir.path());
    let grund = einer(m.move_items(&[it.id], &z).await).error.unwrap();
    assert!(grund.starts_with("Zu wenig Platz auf "), "{grund}");
    assert!(dateien(&z).is_empty());
    let grund = einer(m.move_items(&[it.id], &dir.path().join("gibt/es/nicht")).await).error.unwrap();
    assert!(grund.starts_with("Ordner nicht gefunden: "), "{grund}");
    assert!(!dir.path().join("gibt").exists());
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(3 * MB));
    // Auf demselben Laufwerk braucht der Umzug keinen Platz
    m.set_move_probe(false, |_| {});
    assert_eq!(einer(m.move_items(&[it.id], &z).await).error, None);
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn benutzte_datei_bleibt_wo_sie_ist() {
    use std::os::windows::fs::OpenOptionsExt;
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    fertig(&m, it.id).await;
    let z = ziel(dir.path());
    let offen = std::fs::OpenOptions::new().read(true).share_mode(1).open(&it.path).unwrap();
    for kopieren in [false, true] {
        m.set_move_probe(kopieren, |_| {});
        let r = einer(m.move_items(&[it.id], &z).await);
        assert_eq!(r.error.as_deref(), Some("Die Datei wird gerade von einem anderen Programm benutzt."));
        assert!(dateien(&z).is_empty());
    }
    drop(offen);
    assert_eq!(einer(m.move_items(&[it.id], &z).await).error, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn umbenennen() {
    let size = 12 * MB;
    let srv = langsam(size).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    warte(&m, it.id, |_, done| done > MB).await;
    let laden = dir.path().join("laden");
    std::fs::write(laden.join("belegt.bin"), b"fremd").unwrap();

    assert!(m.rename_item(it.id, "belegt.bin").await.is_err());
    assert!(m.rename_item(it.id, "a/b").await.is_err());
    assert!(m.rename_item(it.id, r"..\b").await.is_err());
    assert!(m.rename_item(it.id, "  ").await.is_err());
    assert_eq!(m.get(it.id).unwrap().path, it.path);

    // Auch waehrend des Ladens
    let p = m.rename_item(it.id, "Mein Film.mkv").await.unwrap();
    assert_eq!(Path::new(&p), laden.join("Mein Film.mkv"));
    srv.set(Config::new(size));
    let ende = fertig(&m, it.id).await;
    assert_eq!((ende.filename.as_str(), &ende.path), ("Mein Film.mkv", &p));
    // Nur Gross und klein
    let p = m.rename_item(it.id, "mein film.mkv").await.unwrap();
    assert!(p.ends_with("mein film.mkv"));
    assert_eq!(sha256_file(Path::new(&p)), expected_sha256(size));
    assert_eq!(std::fs::read(laden.join("belegt.bin")).unwrap(), b"fremd");
    assert_eq!(dateien(dir.path()).len(), 2);
}

/// Vor dem ersten Start steht der Name nur vorlaeufig fest. Der vom Nutzer gilt trotzdem.
#[tokio::test(flavor = "multi_thread")]
async fn eigener_name_gewinnt_gegen_den_des_servers() {
    let mut cfg = Config::new(MB);
    cfg.filename = Some("server.bin".into());
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let bald = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64 + 3600;
    let opts = AddOptions { start: true, scheduled_at: Some(bald), ..Default::default() };
    let it = m.add(&srv.url("/file"), opts).await.unwrap();
    m.rename_item(it.id, "meins.bin").await.unwrap();
    m.schedule(it.id, None).await.unwrap();
    let ende = fertig(&m, it.id).await;
    assert_eq!(ende.filename, "meins.bin");
    assert_eq!(dateien(dir.path()), [dir.path().join("laden").join("meins.bin")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn gemeinsam_benutzte_datei_zieht_nicht_um() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let a = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    fertig(&m, a.id).await;
    std::fs::remove_file(&a.path).unwrap();
    let b = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    fertig(&m, b.id).await;
    assert_eq!(a.path, b.path);
    for id in [a.id, b.id] {
        let r = einer(m.move_items(&[id], &ziel(dir.path())).await);
        assert_eq!(r.error.as_deref(), Some("Mehrere Einträge benutzen diese Datei."));
    }
    assert_eq!(sha256_file(Path::new(&b.path)), expected_sha256(MB));
}

#[tokio::test(flavor = "multi_thread")]
async fn verschwundene_datei_faellt_auf_und_laedt_im_selben_eintrag_neu() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    fertig(&m, it.id).await;
    assert_eq!(m.missing_files().unwrap(), [] as [i64; 0]);
    std::fs::remove_file(&it.path).unwrap();
    assert_eq!(m.missing_files().unwrap(), [it.id]);
    assert_eq!(einer(m.move_items(&[it.id], &ziel(dir.path())).await).error.as_deref(), Some("Datei nicht mehr da"));

    let (neu, wie) = m.add_or_reuse(&srv.url("/file"), start()).await.unwrap();
    assert_eq!((neu.id, wie), (it.id, Added::New));
    let ende = fertig(&m, it.id).await;
    assert_eq!(ende.path, it.path);
    assert_eq!(m.list().unwrap().len(), 1);
    assert_eq!(m.missing_files().unwrap(), [] as [i64; 0]);
}

/// „Neu laden“ nach dem Umzug schreibt an den neuen Ort.
#[tokio::test(flavor = "multi_thread")]
async fn neu_laden_folgt_dem_neuen_pfad() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    fertig(&m, it.id).await;
    let z = ziel(dir.path());
    assert_eq!(einer(m.move_items(&[it.id], &z).await).error, None);
    m.redownload_items(&[it.id]).await.unwrap();
    let ende = fertig(&m, it.id).await;
    assert_eq!(Path::new(&ende.path), z.join("file"));
    assert_eq!(dateien(dir.path()), [z.join("file")]);
}

/// Leere Paketordner verschwinden, Velos eigener Ordner und fremde Ordner nie.
#[tokio::test(flavor = "multi_thread")]
async fn leerer_paketordner_verschwindet() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let (paket, fremd) = (dir.path().join("laden/Paket"), dir.path().join("fremd"));
    let z = ziel(dir.path());
    for (ordner, bleibt) in [(&paket, false), (&fremd, true)] {
        let it = m.add(&srv.url("/file"), AddOptions { dir: Some(ordner.clone()), ..start() }).await.unwrap();
        m.fill_slots().await;
        fertig(&m, it.id).await;
        assert_eq!(einer(m.move_items(&[it.id], &z).await).error, None);
        assert_eq!(ordner.exists(), bleibt);
    }
    assert!(dir.path().join("laden").exists());
}

/// Bis 0.5.3 blieben fertige Dateien „sparse“, Windows bindet solche ISO-Dateien nicht ein.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn fertige_dateien_sind_nach_dem_umzug_nicht_sparse() {
    use std::os::windows::fs::MetadataExt;
    let sparse = |p: &str| std::fs::metadata(p).unwrap().file_attributes() & 0x200 != 0;
    for kopieren in [false, true] {
        let srv = spawn(Config::new(MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let m = open(dir.path());
        m.set_move_probe(kopieren, |_| {});
        let it = m.add(&srv.url("/file"), start()).await.unwrap();
        m.fill_slots().await;
        let it = fertig(&m, it.id).await;
        velo_engine::mark_sparse(&std::fs::OpenOptions::new().write(true).open(&it.path).unwrap());
        assert!(sparse(&it.path));
        let zeit = std::fs::metadata(&it.path).unwrap().modified().unwrap();
        let r = einer(m.move_items(&[it.id], &ziel(dir.path())).await);
        assert_eq!(r.error, None);
        assert!(!sparse(&r.path), "kopieren: {kopieren}");
        assert_eq!(std::fs::metadata(&r.path).unwrap().modified().unwrap(), zeit);
        assert_eq!(sha256_file(Path::new(&r.path)), expected_sha256(MB));
    }
}

/// Die Warnung vor Dateien aus dem Internet darf durch einen Umzug weder verschwinden noch entstehen.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn markierung_aus_dem_internet_zieht_mit_um() {
    let zone = |p: &str| std::fs::read_to_string(format!("{p}:Zone.Identifier")).ok();
    for kopieren in [false, true] {
        let srv = spawn(Config::new(MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let m = open(dir.path());
        m.set_move_probe(kopieren, |_| {});
        let it = m.add(&srv.url("/file"), start()).await.unwrap();
        m.fill_slots().await;
        let it = fertig(&m, it.id).await;
        let zeit = std::fs::metadata(&it.path).unwrap().modified().unwrap();
        let markiert = Some("[ZoneTransfer]\r\nZoneId=3\r\n".to_string());
        let r = einer(m.move_items(&[it.id], &ziel(dir.path())).await);
        assert_eq!((r.error, zone(&r.path)), (None, markiert.clone()), "kopieren: {kopieren}");
        assert_eq!(std::fs::metadata(&r.path).unwrap().modified().unwrap(), zeit);
        let neu = m.rename_item(it.id, "anders.iso").await.unwrap();
        assert_eq!(zone(&neu), markiert);

        // Vom Nutzer zugelassen
        std::fs::remove_file(format!("{neu}:Zone.Identifier")).unwrap();
        let r = einer(m.move_items(&[it.id], &dir.path().join("laden")).await);
        assert_eq!((r.error, zone(&r.path)), (None, None));
    }
}
