//! Reihenfolge, Sammelaktionen und Entfernen mit Papierkorb.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use velo_core::{AddOptions, Added, FileMode, Item, Manager, Settings};
use velo_store::State;
use velo_testserver::{Config, TestServer, spawn};

const MB: u64 = 1024 * 1024;

fn open(dir: &Path, parallel: usize) -> Manager {
    let s = Settings { max_parallel: parallel, auto_parallel: false, ..Settings::new(dir.to_path_buf()) };
    Manager::open(&dir.join("velo.db"), s).unwrap()
}

async fn server(size: u64, bps: Option<u64>) -> TestServer {
    let mut cfg = Config::new(size);
    cfg.throttle_bps = bps;
    spawn(cfg).await
}

async fn add(m: &Manager, srv: &TestServer, n: usize) -> Vec<Item> {
    let mut out = Vec::new();
    for i in 0..n {
        let opts = AddOptions { start: true, filename: Some(format!("d{i}.bin")), ..Default::default() };
        out.push(m.add(&srv.url("/file"), opts).await.unwrap());
    }
    out
}

async fn until(m: &Manager, id: i64, pred: impl Fn(&Item) -> bool) {
    let t = Instant::now();
    while !pred(&m.get(id).unwrap()) {
        assert!(t.elapsed() < Duration::from_secs(20), "{:?}", m.get(id));
        m.tick(false);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn state(m: &Manager, id: i64) -> State {
    m.get(id).unwrap().state
}

fn part(it: &Item) -> PathBuf {
    velo_engine::part_path(Path::new(&it.path))
}

#[tokio::test(flavor = "multi_thread")]
async fn nach_vorn_geschobener_download_startet_als_naechster() {
    let srv = server(8 * MB, Some(MB / 4)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 1);
    let d = add(&m, &srv, 4).await;
    until(&m, d[0].id, |i| i.state == State::Running).await;
    m.reorder(&[d[3].id], Some(d[1].id)).unwrap();
    assert_eq!(state(&m, d[0].id), State::Running, "Laufendes bleibt");
    m.pause(d[0].id).await.unwrap();
    until(&m, d[3].id, |i| i.state == State::Running).await;
    assert_eq!(state(&m, d[1].id), State::Queued);
    // ans Ende, uebersteht den Neustart
    m.reorder(&[d[1].id], None).unwrap();
    m.checkpoint_all().await;
    drop(m);
    let m = open(dir.path(), 1);
    let mut l = m.list().unwrap();
    l.sort_by_key(|i| i.position);
    assert_eq!(l.last().unwrap().id, d[1].id);
}

#[tokio::test(flavor = "multi_thread")]
async fn auswahl_pausieren_und_fortsetzen() {
    let srv = server(8 * MB, Some(MB / 4)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 2);
    let d = add(&m, &srv, 5).await;
    until(&m, d[1].id, |i| i.state == State::Running).await;
    let chosen = [d[0].id, d[1].id, d[2].id];
    m.pause_items(&chosen).await.unwrap();
    // Beide ruecken gleichzeitig nach, in beliebiger Reihenfolge
    until(&m, d[3].id, |i| i.state == State::Running).await;
    until(&m, d[4].id, |i| i.state == State::Running).await;
    assert!(chosen.iter().all(|&i| state(&m, i) == State::Paused));
    m.resume_items(&chosen).await.unwrap();
    assert!(chosen.iter().all(|&i| state(&m, i) == State::Queued), "verdraengt niemanden");
    assert_eq!(state(&m, d[3].id), State::Running);
}

/// Die Schleife fuellt freie Plaetze jede Sekunde: Der Platz gehoert trotzdem dem Gewaehlten.
#[tokio::test(flavor = "multi_thread")]
async fn start_von_hand_startet_immer_den_gewaehlten() {
    let srv = server(64 * MB, Some(MB / 4)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 2);
    let _l = m.spawn_loop(|_| {});
    let d = add(&m, &srv, 8).await;
    until(&m, d[1].id, |i| i.state == State::Running).await;
    for &k in &[7usize, 4, 6, 3, 5, 2] {
        m.resume(d[k].id).await.unwrap();
        until(&m, d[k].id, |i| i.state == State::Running).await;
        assert_eq!(state(&m, d[0].id), State::Running, "der aelteste laeuft weiter");
        tokio::time::sleep(Duration::from_millis(170 * k as u64)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn entfernen_behaelt_fertige_dateien_und_raeumt_angefangenes_weg() {
    let quick = server(1000, None).await;
    let slow = server(8 * MB, Some(MB / 4)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let done = add(&m, &quick, 1).await.remove(0);
    until(&m, done.id, |i| i.state == State::Done).await;
    let half = add(&m, &slow, 1).await.remove(0);
    until(&m, half.id, |_| part(&half).exists()).await;
    let r = m.remove_items(&[done.id, half.id], FileMode::Keep).await.unwrap();
    assert_eq!((r.removed.len(), r.failed.len()), (2, 0));
    assert!(Path::new(&done.path).exists(), "fertige Datei bleibt");
    assert!(!part(&half).exists() && !Path::new(&half.path).exists());
    assert!(m.list().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn papierkorb_bekommt_nur_fertiges_und_eine_ablehnung_behaelt_den_eintrag() {
    let quick = server(1000, None).await;
    let slow = server(8 * MB, Some(MB / 4)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let calls: Arc<Mutex<Vec<Vec<PathBuf>>>> = Default::default();
    let log = calls.clone();
    m.set_trash(move |paths| {
        log.lock().unwrap().push(paths.to_vec());
        paths
            .iter()
            .map(|p| if p.ends_with("d1.bin") { Err("in Benutzung".into()) } else { std::fs::remove_file(p).map_err(|e| e.to_string()) })
            .collect()
    });
    let d = add(&m, &quick, 3).await;
    for i in &d {
        until(&m, i.id, |i| i.state == State::Done).await;
    }
    let half = add(&m, &slow, 1).await.remove(0);
    until(&m, half.id, |_| part(&half).exists()).await;
    let ids: Vec<i64> = d.iter().chain([&half]).map(|i| i.id).collect();
    let r = m.remove_items(&ids, FileMode::Trash).await.unwrap();
    assert_eq!(r.failed.iter().map(|f| (f.id, f.reason.as_str())).collect::<Vec<_>>(), [(d[1].id, "in Benutzung")]);
    let calls = calls.lock().unwrap();
    assert_eq!((calls.len(), calls[0].len()), (1, 3), "ein Aufruf, nur Fertiges");
    assert!(Path::new(&d[1].path).exists() && !Path::new(&d[0].path).exists() && !part(&half).exists());
    assert_eq!(m.list().unwrap().iter().map(|i| i.id).collect::<Vec<_>>(), [d[1].id]);
}

#[tokio::test(flavor = "multi_thread")]
async fn trotzdem_neu_laden_ersetzt_die_alte_datei_erst_am_ende() {
    let slow = server(4 * MB, Some(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 2);
    let it = add(&m, &slow, 1).await.remove(0);
    until(&m, it.id, |i| i.state == State::Done).await;
    let path = Path::new(&it.path);
    let good = std::fs::read(path).unwrap();
    // Datei kaputt, Groesse stimmt: Velo haelt sie fuer geladen
    std::fs::write(path, vec![0u8; good.len()]).unwrap();
    let opts = || AddOptions { start: true, filename: Some("d0.bin".into()), ..Default::default() };
    let (same, how) = m.add_or_reuse(&slow.url("/file?neu"), opts()).await.unwrap();
    assert_eq!((same.id, how), (it.id, Added::Already));

    m.redownload_items(&[it.id]).await.unwrap();
    assert!(m.get(it.id).unwrap().url.ends_with("?neu"), "frischer Link");
    until(&m, it.id, |_| part(&it).exists()).await;
    assert_eq!(std::fs::metadata(path).unwrap().len(), good.len() as u64, "alte Datei noch da");
    until(&m, it.id, |i| i.state == State::Done).await;
    assert!(std::fs::read(path).unwrap() == good && !part(&it).exists());

    // Abgebrochen und entfernt: die alte Datei ueberlebt, vor und nach dem ersten Byte
    m.redownload_items(&[it.id]).await.unwrap();
    until(&m, it.id, |i| i.done > 0).await;
    m.remove_items(&[it.id], FileMode::Keep).await.unwrap();
    assert!(std::fs::read(path).unwrap() == good && !part(&it).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn ersetzen_laedt_genau_an_den_gewaehlten_ort() {
    let slow = server(4 * MB, Some(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 2);
    // Dieselbe Datei liegt schon im normalen Download-Ordner
    let first = add(&m, &slow, 1).await.remove(0);
    until(&m, first.id, |i| i.state == State::Done).await;
    let good = std::fs::read(&first.path).unwrap();
    let other = dir.path().join("gewaehlt");
    std::fs::create_dir(&other).unwrap();
    let path = other.join("d0.bin");
    std::fs::write(&path, "kaputt").unwrap();
    let opts = || AddOptions {
        start: true,
        filename: Some("d0.bin".into()),
        dir: Some(other.clone()),
        replace: true,
        ..Default::default()
    };
    let (it, how) = m.add_or_reuse(&slow.url("/file"), opts()).await.unwrap();
    assert_eq!((Path::new(&it.path), how), (path.as_path(), Added::New));
    // Erst der Inhalt, dann der Stand: So war der Download beim Lesen sicher noch nicht fertig
    until(&m, it.id, |_| part(&it).exists()).await;
    let old = std::fs::read(&path).unwrap();
    let state = m.get(it.id).unwrap().state;
    assert_eq!(state, State::Running, "Testdownload zu schnell");
    assert!(old == b"kaputt", "alte Datei bleibt bis zum Schluss");
    // Noch einmal waehrend des Ladens: kein zweiter Eintrag
    assert_eq!(m.add_or_reuse(&slow.url("/file"), opts()).await.unwrap().0.id, it.id);
    until(&m, it.id, |i| i.state == State::Done).await;
    assert!(std::fs::read(&path).unwrap() == good);

    // Fertiger Eintrag an diesem Ort: derselbe Eintrag laedt neu
    std::fs::write(&path, "wieder kaputt").unwrap();
    let (again, how) = m.add_or_reuse(&slow.url("/file"), opts()).await.unwrap();
    assert_eq!((again.id, how), (it.id, Added::New));
    until(&m, it.id, |i| i.state == State::Done).await;
    assert!(std::fs::read(&path).unwrap() == good);
    let names: Vec<_> = std::fs::read_dir(&other).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["d0.bin"], "nichts daneben");
}

/// Leitung zum Testserver, die sich kappen laesst.
async fn cable(to: std::net::SocketAddr) -> (String, tokio::sync::watch::Sender<bool>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/file", l.local_addr().unwrap());
    let (on, rx) = tokio::sync::watch::channel(true);
    tokio::spawn(async move {
        while let Ok((mut a, _)) = l.accept().await {
            let mut rx = rx.clone();
            if !*rx.borrow() {
                continue; // Verbindung faellt sofort wieder weg
            }
            tokio::spawn(async move {
                let Ok(mut b) = tokio::net::TcpStream::connect(to).await else { return };
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut a, &mut b) => {}
                    _ = rx.wait_for(|on| !on) => {}
                }
            });
        }
    });
    (url, on)
}

#[tokio::test(flavor = "multi_thread")]
async fn nach_netzausfall_geht_es_von_selbst_weiter() {
    let srv = server(MB, None).await;
    let (url, on) = cable(srv.addr).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 1);
    let mut ids = Vec::new();
    for i in 0..3 {
        let opts = AddOptions { filename: Some(format!("n{i}.bin")), ..Default::default() };
        ids.push(m.add(&url, opts).await.unwrap().id);
    }
    on.send(false).unwrap();
    m.resume_all().await.unwrap();
    for &id in &ids {
        until(&m, id, |i| i.error.is_some()).await;
        assert_eq!(m.get(id).unwrap().state, State::Queued, "Netzausfall ist kein Fehler");
    }
    on.send(true).unwrap();
    let _loop = m.spawn_loop(|_| {});
    // Von Hand geht es sofort, der Rest folgt von selbst
    m.resume(ids[2]).await.unwrap();
    for &id in &ids {
        until(&m, id, |i| i.state == State::Done).await;
        assert_eq!(m.get(id).unwrap().error, None);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn langer_ausfall_waehrend_des_ladens_kostet_keine_daten() {
    // So langsam, dass die Leitung sicher mitten im Laden gekappt wird
    let size = 32 * MB;
    let srv = server(size, Some(MB / 4)).await;
    let (url, on) = cable(srv.addr).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 1);
    let _loop = m.spawn_loop(|_| {});
    let it = m.add(&url, AddOptions { start: true, ..Default::default() }).await.unwrap();
    until(&m, it.id, |i| i.done > MB).await;
    on.send(false).unwrap();
    assert!(m.get(it.id).unwrap().done < size, "zu frueh fertig");
    // Erst gibt die Engine auf, dann uebernimmt die Warteschlange
    let t = Instant::now();
    while m.get(it.id).unwrap().error.is_none() {
        assert!(t.elapsed() < Duration::from_secs(120), "{:?}", m.get(it.id));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let cut = m.get(it.id).unwrap();
    assert!(cut.state == State::Queued && cut.done > MB, "{cut:?}");
    let before = srv.stats.bytes_sent.load(std::sync::atomic::Ordering::SeqCst);
    on.send(true).unwrap();
    let t = Instant::now();
    while m.get(it.id).unwrap().state != State::Done {
        assert!(t.elapsed() < Duration::from_secs(90), "{:?}", m.get(it.id));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let more = srv.stats.bytes_sent.load(std::sync::atomic::Ordering::SeqCst) - before;
    assert!(more < size - MB / 2, "setzt fort statt von vorn: {more}");
    assert_eq!(velo_testserver::sha256_file(Path::new(&it.path)), velo_testserver::expected_sha256(size));
}

#[tokio::test(flavor = "multi_thread")]
async fn alle_fortsetzen_wartet_nach_netzausfall_nicht() {
    let srv = server(MB, None).await;
    let (url, on) = cable(srv.addr).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 1);
    let id = m.add(&url, AddOptions::default()).await.unwrap().id;
    on.send(false).unwrap();
    m.resume_all().await.unwrap();
    until(&m, id, |i| i.error.is_some()).await;
    m.pause(id).await.unwrap();
    on.send(true).unwrap();
    // Ohne Schleife startet nur `resume_all` selbst etwas. Liesse es die Wartezeit stehen, kaeme der
    // Download nie in Gang.
    m.resume_all().await.unwrap();
    until(&m, id, |i| i.state == State::Done).await;
}
