//! Dateien nie verlieren, nie verwechseln: Teildateien, Platzhalter, Entfernen, Wiedererkennen.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use velo_core::{AddOptions, Added, Item, Manager, Settings};
use velo_store::{NewDownload, State, Store};
use velo_testserver::{Config, Page, PageServer, TestServer, expected_sha256, sha256_file, spawn, spawn_pages};

const MB: u64 = 1 << 20;

fn settings(dir: &Path, max_parallel: usize) -> Settings {
    Settings { max_parallel, auto_parallel: false, ..Settings::new(dir.to_path_buf()) }
}

fn open(dir: &Path) -> Manager {
    Manager::open(&dir.join("velo.db"), settings(dir, 4)).unwrap()
}

fn start() -> AddOptions {
    AddOptions { start: true, ..Default::default() }
}

fn teil(path: &str) -> PathBuf {
    velo_engine::part_path(Path::new(path))
}

fn anfragen(srv: &TestServer) -> usize {
    srv.stats.requests.load(Ordering::SeqCst)
}

/// Ruft `tick` auf, bis `pred` auf den Live-Stand oder den gespeicherten Eintrag passt (max. 30 s).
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

/// Gedrosselter Server fuer Downloads, die unterwegs angehalten werden.
async fn langsam(size: u64) -> TestServer {
    let mut cfg = Config::new(size);
    cfg.throttle_bps = Some(MB);
    spawn(cfg).await
}

/// Haelt das Ziel fest wie ein Virenscanner: alles geladen, aber das Umbenennen gelingt nicht.
#[cfg(windows)]
fn sperren(path: &str) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).share_mode(0).open(path).unwrap()
}

/// Laedt alles bis auf das Umbenennen: Das Ziel ist gesperrt, solange der Rueckgabewert lebt.
#[cfg(windows)]
async fn nur_noch_umbenennen(m: &Manager, url: &str, size: u64) -> (Item, std::fs::File) {
    let it = m.add(url, AddOptions::default()).await.unwrap();
    let lock = sperren(&it.path);
    m.resume(it.id).await.unwrap();
    warte(m, it.id, |_, done| done == size).await;
    (it, lock)
}

/// K1: Wird ein Download beim Anhalten noch fertig, ist er fertig. Nichts wird neu geladen.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn beim_anhalten_fertig_geworden_gilt_als_fertig() {
    use std::sync::{Arc, atomic::AtomicBool};
    let size = MB + 5;
    for wie in ["vpn", "weniger", "pause", "entfernen", "leeren"] {
        let srv = spawn(Config::new(size)).await;
        let dir = tempfile::tempdir().unwrap();
        let mut s = settings(dir.path(), 2);
        s.interface = Some("vpn0".into());
        let m = Manager::open(&dir.path().join("velo.db"), s.clone()).unwrap();
        let da = Arc::new(AtomicBool::new(true));
        let d = da.clone();
        m.set_resolver(move |_| d.load(Ordering::SeqCst).then(|| "127.0.0.1".parse().unwrap()));
        m.check_network().await;
        // Aelterer Download, damit "weniger" den zweiten trifft
        let bremse = langsam(30 * MB).await;
        m.add(&bremse.url("/file"), start()).await.unwrap();
        m.fill_slots().await;

        let (it, lock) = nur_noch_umbenennen(&m, &srv.url("/file"), size).await;
        let before = anfragen(&srv);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            drop(lock);
        });
        match wie {
            "vpn" => {
                da.store(false, Ordering::SeqCst);
                m.check_network().await;
            }
            "weniger" => {
                s.max_parallel = 1;
                m.set_settings(s).await.unwrap();
            }
            "pause" => m.pause(it.id).await.unwrap(),
            "entfernen" => m.remove(it.id, false).await.unwrap(),
            _ => {
                m.clear(true, true).await.unwrap();
            }
        }
        if let Ok(row) = m.get(it.id) {
            assert_eq!((row.state, row.done, row.error), (State::Done, size, None), "{wie}");
            assert!(m.tick(false).iter().any(|t| t.id == it.id && t.state == State::Done), "{wie}: Ende nicht gemeldet");
        }
        assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size), "{wie}");
        assert!(!teil(&it.path).exists(), "{wie}: Teildatei liegt noch da");
        assert_eq!(anfragen(&srv), before, "{wie}: erneut geladen");
    }
}

/// K1: Alles geladen, nur das Umbenennen fehlt. Das holt der naechste Start nach, auch nach
/// einem Neustart, ohne Server und auch ohne Range-Unterstuetzung.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn vollstaendige_teildatei_wird_nur_noch_umbenannt() {
    let size = MB + 5;
    for (ranges, pause) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut cfg = Config::new(size);
        cfg.ranges = ranges;
        let srv = spawn(cfg).await;
        let dir = tempfile::tempdir().unwrap();
        let m = open(dir.path());
        let it = m.add(&srv.url("/file"), AddOptions::default()).await.unwrap();
        let lock = sperren(&it.path);
        m.resume(it.id).await.unwrap();
        // Alles geschrieben, ab jetzt scheitert 2 s lang das Umbenennen
        warte(&m, it.id, |_, done| done == size).await;
        if pause {
            m.pause(it.id).await.unwrap();
        } else {
            warte(&m, it.id, |s, _| s == State::Failed).await;
        }
        let row = m.get(it.id).unwrap();
        assert_eq!(row.state, if pause { State::Paused } else { State::Failed });
        assert_eq!(row.done, size, "Range: {ranges}, Pause: {pause}");
        drop((lock, m, srv));

        let m = open(dir.path());
        m.resume(it.id).await.unwrap();
        warte(&m, it.id, |s, _| s != State::Queued && s != State::Running).await;
        let row = m.get(it.id).unwrap();
        assert_eq!((row.state, row.done, row.error), (State::Done, size, None), "Range: {ranges}, Pause: {pause}");
        assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size));
    }
}

/// Fehlt die Teildatei, ist auch der gemerkte Stand wertlos. Sonst haelt Velo nach einem Absturz
/// leere Stellen der neuen Teildatei fuer geladen.
#[tokio::test(flavor = "multi_thread")]
async fn verschwundene_teildatei_macht_den_stand_ungueltig() {
    let size = 8 * MB;
    let srv = langsam(size).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    warte(&m, it.id, |_, done| done > size / 2).await;
    m.pause(it.id).await.unwrap();
    std::fs::remove_file(teil(&it.path)).unwrap();
    m.resume(it.id).await.unwrap();
    m.fill_slots().await;
    assert_eq!(m.get(it.id).unwrap().state, State::Running);
    drop(m); // Absturz vor dem naechsten Zwischenstand
    tokio::time::sleep(Duration::from_millis(200)).await;

    let m = open(dir.path());
    m.resume(it.id).await.unwrap();
    fertig(&m, it.id).await;
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size));
}

/// K2: Entfernen raeumt den Platzhalter weg, die Teildatei nur auf Wunsch.
#[tokio::test(flavor = "multi_thread")]
async fn entfernen_eines_unfertigen_eintrags() {
    let size = 8 * MB;
    let srv = langsam(size).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    for (leeren, datei) in [(false, true), (true, true), (false, false), (true, false)] {
        let it = m.add(&srv.url("/file"), start()).await.unwrap();
        assert!(it.path.ends_with("file"), "Name war nicht wieder frei: {}", it.path);
        warte(&m, it.id, |_, done| done > MB).await;
        assert_eq!(std::fs::metadata(&it.path).unwrap().len(), 0, "Platzhalter");
        if leeren {
            assert_eq!(m.clear(true, datei).await.unwrap(), 1);
        } else {
            m.remove(it.id, datei).await.unwrap();
        }
        assert!(!Path::new(&it.path).exists(), "Platzhalter bleibt liegen (leeren: {leeren}, datei: {datei})");
        assert_eq!(teil(&it.path).exists(), !datei, "Teildatei (leeren: {leeren}, datei: {datei})");
    }
    // Es liegt noch eine Teildatei ohne Eintrag: frisch beginnen, Ergebnis stimmt
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    fertig(&m, it.id).await;
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size));
    assert!(!teil(&it.path).exists());
}

/// K2: Den Namen eines unfertigen Eintrags bekommt niemand sonst, auch wenn der Platzhalter fehlt.
#[tokio::test(flavor = "multi_thread")]
async fn geloeschter_platzhalter_gibt_den_namen_nicht_frei() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let a = m.add(&srv.url("/file"), AddOptions::default()).await.unwrap();
    std::fs::remove_file(&a.path).unwrap();
    let b = m.add(&srv.url("/file"), AddOptions::default()).await.unwrap();
    assert_ne!(a.path, b.path, "beide schreiben in dieselbe Teildatei");
}

/// K2: Ein neuer Download auf demselben Pfad loescht den Vermerk "schon geladen".
#[tokio::test(flavor = "multi_thread")]
async fn neuer_download_loescht_den_vermerk_der_alten_datei() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let vermerk = |path: &str| {
        Store::open(&dir.path().join("velo.db")).unwrap().get_kv(&format!("fertig:{}", path.to_lowercase())).unwrap()
    };
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    fertig(&m, it.id).await;
    m.clear(false, false).await.unwrap();
    assert!(vermerk(&it.path).is_some());
    std::fs::remove_file(&it.path).unwrap();
    let neu = m.add(&srv.url("/file"), AddOptions::default()).await.unwrap();
    assert_eq!(neu.path, it.path);
    assert_eq!(vermerk(&it.path), None);
}

/// K2: "Schon geladen" nur, wenn die Zieldatei selbst vollstaendig ist.
#[tokio::test(flavor = "multi_thread")]
async fn leere_zieldatei_gilt_nie_als_schon_geladen() {
    // Server nennt keine Groesse: Velo kennt nur die geladene Menge
    let body = vec![7u8; 5000];
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/ohne-groesse.bin", l.local_addr().unwrap());
    let antwort = [b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n", &body[..]].concat();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut s, _)) = l.accept().await {
            let _ = s.read(&mut [0; 2048]).await;
            let _ = s.write_all(&antwort).await;
            let _ = s.shutdown().await;
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let (it, how) = m.add_or_reuse(&url, start()).await.unwrap();
    assert_eq!(how, Added::New);
    fertig(&m, it.id).await;
    assert_eq!(std::fs::read(&it.path).unwrap(), body);
    assert_eq!(m.add_or_reuse(&url, start()).await.unwrap().1, Added::Already, "gleiche Kennung");
    std::fs::write(&it.path, b"").unwrap();
    assert_eq!(m.add_or_reuse(&url, start()).await.unwrap().1, Added::New, "Datei ist leer");
}

/// K3: Zwei Eintraege, eine Datei: Der alte darf die Datei des neuen nicht mitnehmen.
#[tokio::test(flavor = "multi_thread")]
async fn entfernen_laesst_dateien_anderer_eintraege_liegen() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let alt = m.add(&srv.url("/file"), start()).await.unwrap();
    fertig(&m, alt.id).await;
    std::fs::remove_file(&alt.path).unwrap();
    let neu = m.add(&srv.url("/file"), start()).await.unwrap();
    assert_eq!(alt.path, neu.path);
    fertig(&m, neu.id).await;
    m.remove(alt.id, true).await.unwrap();
    assert_eq!(sha256_file(Path::new(&neu.path)), expected_sha256(MB), "Datei des anderen Eintrags geloescht");
    m.remove(neu.id, true).await.unwrap();
    assert!(!Path::new(&neu.path).exists());
}

/// K3: Auch mit 500 Eintraegen geht das Leeren schnell.
#[tokio::test(flavor = "multi_thread")]
async fn fuenfhundert_eintraege_leeren() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velo.db");
    let info = velo_engine::ProbeInfo {
        final_url: "http://127.0.0.1:9/x".into(),
        size: Some(4),
        ranges: true,
        etag: None,
        last_modified: None,
        filename: "x".into(),
        content_type: None,
    };
    let pfad = |i: usize| dir.path().join(format!("datei {i}.bin"));
    {
        let mut st = Store::open(&db).unwrap();
        for i in 0..500 {
            let path = pfad(i);
            let id = st
                .insert(&NewDownload {
                    url: "http://127.0.0.1:9/x",
                    path: &path,
                    info: &info,
                    state: State::Paused,
                    connections: 1,
                    limit_bps: 0,
                    category: None,
                    headers: &[],
                    retry_at: None,
                    scheduled_at: None,
                })
                .unwrap();
            if i % 2 == 0 {
                std::fs::write(&path, b"voll").unwrap();
                st.save_checkpoint(id, &[], 4).unwrap();
                st.set_state(id, State::Done, None).unwrap();
            } else {
                std::fs::write(&path, b"").unwrap();
                std::fs::write(velo_engine::part_path(&path), b"teil").unwrap();
            }
        }
    }
    let m = open(dir.path());
    let t = std::time::Instant::now();
    assert_eq!(m.clear(true, true).await.unwrap(), 500);
    let dauer = t.elapsed();
    // Auf einem ausgelasteten PC dauert jeder Zugriff laenger: dann zaehlt der Vergleich mit den
    // blossen Schreib- und Loeschvorgaengen unter derselben Last
    let t = std::time::Instant::now();
    {
        let st = Store::open(&dir.path().join("vergleich.db")).unwrap();
        for i in 0..500 {
            let path = dir.path().join(format!("vergleich {i}"));
            std::fs::write(&path, b"teil").unwrap();
            st.set_kv(&format!("{i}"), "x").unwrap();
            std::fs::remove_file(&path).unwrap();
        }
    }
    let vergleich = t.elapsed();
    println!("500 Eintraege geleert in {dauer:?}, Vergleich {vergleich:?}");
    assert!(dauer < (3 * vergleich).max(Duration::from_secs(3)), "{dauer:?}, Vergleich {vergleich:?}");
    assert!(m.list().unwrap().is_empty());
    for i in 0..500 {
        assert_eq!(pfad(i).exists(), i % 2 == 0, "Datei {i}");
        assert!(!velo_engine::part_path(&pfad(i)).exists(), "Teildatei {i}");
    }
}

/// K4: Gleichzeitig hinzugefuegt bekommt jeder Download seinen eigenen Namen.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn gleichzeitiges_hinzufuegen_vergibt_jeden_namen_nur_einmal() {
    let srv = spawn(Config::new(1000)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let mut set = tokio::task::JoinSet::new();
    for _ in 0..60 {
        let (m, url) = (m.clone(), srv.url("/file"));
        set.spawn(async move { m.add(&url, AddOptions::default()).await.unwrap().path });
    }
    let paths: std::collections::HashSet<String> = set.join_all().await.into_iter().collect();
    assert_eq!(paths.len(), 60, "Namen doppelt vergeben");
}

fn datei(path: &str, body: &[u8], etag: Option<&str>) -> Page {
    let p = Page::file(path, "a.bin", body);
    match etag {
        Some(e) => p.header("ETag", e),
        None => p,
    }
}

async fn nochmal(m: &Manager, srv: &PageServer, path: &str) -> (Item, Added) {
    let (it, how) = m.add_or_reuse(&srv.url(path), start()).await.unwrap();
    if how == Added::New {
        fertig(m, it.id).await;
    }
    (it, how)
}

/// K13: Gleiche Adresse heisst nicht gleiche Datei. Erst der Server entscheidet.
#[tokio::test(flavor = "multi_thread")]
async fn geaenderte_datei_unter_gleicher_adresse_wird_neu_geladen() {
    let srv = spawn_pages(vec![datei("/a.bin", b"erste Fassung", Some("\"v1\""))]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let (v1, how) = nochmal(&m, &srv, "/a.bin").await;
    assert_eq!(how, Added::New);

    let hits = srv.hits().len();
    let (same, how) = nochmal(&m, &srv, "/a.bin").await;
    assert_eq!((same.id, how), (v1.id, Added::Already));
    assert!(srv.hits().len() > hits, "Server nicht gefragt");
    // Server nennt keine Kennung: dann zaehlt die Groesse
    srv.set(vec![datei("/a.bin", b"erste Fassung", None)]);
    assert_eq!(nochmal(&m, &srv, "/a.bin").await.1, Added::Already);

    // Gleich gross, andere Kennung
    srv.set(vec![datei("/a.bin", b"neuer  Inhalt", Some("\"v2\""))]);
    let (v2, how) = nochmal(&m, &srv, "/a.bin").await;
    assert_eq!(how, Added::New);
    assert_eq!(std::fs::read(&v2.path).unwrap(), b"neuer  Inhalt");
    assert_eq!(std::fs::read(&v1.path).unwrap(), b"erste Fassung", "alte Datei ueberschrieben");
    assert_eq!(nochmal(&m, &srv, "/a.bin").await.0.id, v2.id);

    // Andere Groesse
    srv.set(vec![datei("/a.bin", b"noch laengerer Inhalt", None)]);
    assert_eq!(nochmal(&m, &srv, "/a.bin").await.1, Added::New);
}

/// K13: Name und Groesse reichen nicht, wenn Kennung oder Datum widersprechen.
#[tokio::test(flavor = "multi_thread")]
async fn gleicher_name_und_groesse_aber_andere_datei() {
    let datum = |path: &str, d: &str| datei(path, b"0123456789", None).header("Last-Modified", d);
    let (mo, di) = ("Mon, 14 Dec 2026 10:00:00 GMT", "Tue, 15 Dec 2026 10:00:00 GMT");
    let srv = spawn_pages(vec![
        datei("/1/a.bin", b"0123456789", Some("\"v1\"")),
        datei("/2/a.bin", b"0123456789", Some("\"v1\"")),
        datei("/3/a.bin", b"9876543210", Some("\"v2\"")),
        datum("/4/a.bin", mo),
        datum("/5/a.bin", di),
    ])
    .await;
    for leeren in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let m = open(dir.path());
        let gleich = async |path: &str| {
            let how = nochmal(&m, &srv, path).await.1;
            if leeren {
                m.clear(false, false).await.unwrap();
            }
            how == Added::Already
        };
        assert!(!gleich("/1/a.bin").await);
        assert!(gleich("/2/a.bin").await, "gleiche Kennung (leeren: {leeren})");
        assert!(!gleich("/3/a.bin").await, "andere Kennung (leeren: {leeren})");

        let dir = tempfile::tempdir().unwrap();
        let m = open(dir.path());
        let gleich = async |path: &str| {
            let how = nochmal(&m, &srv, path).await.1;
            if leeren {
                m.clear(false, false).await.unwrap();
            }
            how == Added::Already
        };
        assert!(!gleich("/4/a.bin").await);
        assert!(gleich("/4/a.bin").await, "gleiches Datum (leeren: {leeren})");
        assert!(!gleich("/5/a.bin").await, "anderes Datum (leeren: {leeren})");
    }
}

/// K13: Liegt die Datei in einem anderen Ordner, bleibt es bei "schon geladen", mit ihrem Pfad.
#[tokio::test(flavor = "multi_thread")]
async fn schon_geladenes_aus_anderem_ordner_nennt_seinen_pfad() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let (it, _) = m.add_or_reuse(&srv.url("/file"), start()).await.unwrap();
    fertig(&m, it.id).await;
    for query in ["", "?neu"] {
        let opts = AddOptions { dir: Some(dir.path().join("anders")), ..start() };
        let (same, how) = m.add_or_reuse(&srv.url(&format!("/file{query}")), opts).await.unwrap();
        assert_eq!((same.id, how, &same.path), (it.id, Added::Already, &it.path));
    }
    assert!(!dir.path().join("anders").exists());
}

/// Wild bedient: anhalten, fortsetzen, Plaetze aendern, waehrend Starts laufen. Am Ende ist
/// jede Datei vollstaendig und keine Teildatei uebrig.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wildes_bedienen_beschaedigt_nichts() {
    let size = 3 * MB;
    let srv = langsam(size).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let schleife = m.spawn_loop(|_| {});
    let mut ids = Vec::new();
    for _ in 0..6 {
        ids.push(m.add(&srv.url("/file"), AddOptions { connections: Some(2), ..start() }).await.unwrap().id);
    }
    let mut set = tokio::task::JoinSet::new();
    for (n, &id) in ids.iter().enumerate() {
        let m = m.clone();
        set.spawn(async move {
            for k in 0..12u64 {
                tokio::time::sleep(Duration::from_millis((n as u64 * 7 + k * 13) % 60)).await;
                m.pause(id).await.unwrap();
                let state = m.get(id).unwrap().state;
                assert!(matches!(state, State::Paused | State::Done), "nach Pause: {state:?}");
                m.resume(id).await.unwrap();
            }
        });
    }
    for k in 0..10 {
        tokio::time::sleep(Duration::from_millis(60)).await;
        m.set_settings(settings(dir.path(), 1 + k % 5)).await.unwrap();
    }
    while let Some(r) = set.join_next().await {
        r.unwrap();
    }
    m.set_settings(settings(dir.path(), 4)).await.unwrap();
    for _ in 0..600 {
        if m.list().unwrap().iter().all(|i| i.state == State::Done) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    schleife.abort();
    for it in m.list().unwrap() {
        assert_eq!((it.state, it.done), (State::Done, size), "{it:?}");
        assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size));
        assert!(!teil(&it.path).exists());
    }
}
