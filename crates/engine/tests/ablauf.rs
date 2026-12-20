//! Teildateien, Abbruch, Zeitlimits und Bindung der Engine.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use velo_engine::{Engine, EngineConfig, Error, ProbeInfo, Request, part_path};
use velo_testserver::{Config, TestServer, expected_sha256, fill, sha256_file, spawn};

const MB: u64 = 1 << 20;

fn engine() -> Engine {
    Engine::new(EngineConfig::default()).unwrap()
}

fn inhalt(size: u64) -> Vec<u8> {
    let mut v = vec![0; size as usize];
    fill(&mut v, 0);
    v
}

fn info(url: &str, size: Option<u64>, ranges: bool) -> ProbeInfo {
    ProbeInfo {
        final_url: url.into(),
        size,
        ranges,
        etag: None,
        last_modified: None,
        filename: "x.bin".into(),
        content_type: None,
    }
}

async fn probe(eng: &Engine, srv: &TestServer) -> ProbeInfo {
    eng.probe(&srv.url("/file"), &Default::default()).await.unwrap()
}

fn anfragen(srv: &TestServer) -> usize {
    srv.stats.requests.load(Ordering::SeqCst)
}

async fn in_kurzer_zeit<T>(was: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), f).await.unwrap_or_else(|_| panic!("{was} haengt"))
}

/// Schickt jeder Verbindung `answer` und haelt sie danach offen. Zaehlt die Verbindungen.
async fn stummer_server(answer: Vec<u8>) -> (String, Arc<AtomicUsize>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/file", l.local_addr().unwrap());
    let count = Arc::new(AtomicUsize::new(0));
    let n = count.clone();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            n.fetch_add(1, Ordering::SeqCst);
            let answer = answer.clone();
            tokio::spawn(async move {
                let mut buf = [0; 4096];
                let _ = s.read(&mut buf).await;
                let _ = s.write_all(&answer).await;
                while matches!(s.read(&mut buf).await, Ok(1..)) {}
            });
        }
    });
    (url, count)
}

// ---- Teildateien ----

#[test]
fn teildatei_haengt_die_endung_an() {
    assert_eq!(part_path(Path::new("d/film.mkv")), PathBuf::from("d/film.mkv.velo-part"));
    assert_eq!(part_path(Path::new("d/ohne")), PathBuf::from("d/ohne.velo-part"));
}

/// Solange geladen wird, ist das Ziel nur der leere Platzhalter: niemand oeffnet versehentlich
/// eine halbe Datei, die schon die volle Groesse hat.
#[tokio::test(flavor = "multi_thread")]
async fn ziel_entsteht_erst_nach_erfolg() {
    for ranges in [true, false] {
        let size = 2 * MB + 5;
        let mut cfg = Config::new(size);
        cfg.ranges = ranges;
        cfg.throttle_bps = Some(4 * MB);
        let srv = spawn(cfg).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, b"").unwrap(); // Platzhalter des Aufrufers
        let eng = engine();
        let d = eng.start(Request::new(probe(&eng, &srv).await, &path)).unwrap();
        while d.progress().received == 0 {
            assert!(!d.is_finished());
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0, "Ziel schon beschrieben (Range: {ranges})");
        assert!(part_path(&path).is_file(), "keine Teildatei (Range: {ranges})");
        d.wait().await.unwrap();
        assert_eq!(sha256_file(&path), expected_sha256(size));
        assert!(!part_path(&path).exists(), "Teildatei liegt noch da (Range: {ranges})");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn abbruch_laesst_das_ziel_unberuehrt() {
    let mut cfg = Config::new(8 * MB);
    cfg.throttle_bps = Some(MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    let eng = engine();
    let d = eng.start(Request::new(probe(&eng, &srv).await, &path)).unwrap();
    d.cancel();
    assert!(matches!(d.wait().await, Err(Error::Cancelled)));
    assert!(!path.exists());
    assert!(part_path(&path).exists());
}

/// Virenscanner und Vorschau halten Dateien gern kurz fest.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn gesperrtes_ziel_wird_erneut_versucht_und_verliert_nichts() {
    use std::os::windows::fs::OpenOptionsExt;
    let sperren = |p: &Path| std::fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(p).unwrap();
    let size = MB + 3;
    let srv = spawn(Config::new(size)).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    let eng = engine();
    let i = probe(&eng, &srv).await;

    // kurz gesperrt: klappt trotzdem
    let lock = sperren(&path);
    let d = eng.start(Request::new(i.clone(), &path)).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    drop(lock);
    in_kurzer_zeit("Umbenennen", d.wait()).await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));

    // dauerhaft gesperrt: Fehler, die fertigen Daten bleiben liegen
    let path = dir.path().join("b.bin");
    let lock = sperren(&path);
    let d = eng.start(Request::new(i.clone(), &path)).unwrap();
    let r = tokio::time::timeout(Duration::from_secs(20), d.wait()).await.unwrap();
    assert!(matches!(r, Err(Error::Io(_))), "{r:?}");
    assert_eq!(sha256_file(&part_path(&path)), expected_sha256(size));

    // danach genuegt das Umbenennen
    drop(lock);
    let before = anfragen(&srv);
    let mut req = Request::new(i, &path);
    req.resume = Some(vec![]);
    in_kurzer_zeit("Fertigstellen", eng.start(req).unwrap().wait()).await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
    assert_eq!(anfragen(&srv), before, "bereits geladene Datei erneut angefragt");
}

/// 0.3.2 schrieb direkt ins Ziel. Solche Staende laedt Velo weiter, nicht neu.
#[tokio::test(flavor = "multi_thread")]
async fn alter_stand_ohne_teildatei_wird_uebernommen() {
    let size = 4 * MB;
    let srv = spawn(Config::new(size)).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("alt.bin");
    let mut old = inhalt(size);
    old[3 * MB as usize..].fill(0);
    std::fs::write(&path, old).unwrap();
    let eng = engine();
    let mut req = Request::new(probe(&eng, &srv).await, &path);
    req.resume = Some(vec![(3 * MB, size)]);
    let d = eng.start(req).unwrap();
    assert!(d.progress().done >= 3 * MB, "alter Stand verworfen");
    d.wait().await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
    // Nicht die Bytes zaehlen: Wird ein Abschnitt geteilt, ist sein Ende oft schon doppelt unterwegs
    let starts = srv.stats.starts.lock().unwrap().clone();
    assert!(!starts.is_empty() && starts.iter().all(|s| *s >= 3 * MB), "neu geladen ab {starts:?}");
    assert!(!part_path(&path).exists());
}

/// Eine vorhandene Teildatei hat Vorrang, das Ziel wird nicht darueber geschoben.
#[tokio::test(flavor = "multi_thread")]
async fn vorhandene_teildatei_geht_vor() {
    let size = 2 * MB;
    let srv = spawn(Config::new(size)).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    std::fs::write(&path, vec![0; size as usize]).unwrap();
    std::fs::write(part_path(&path), inhalt(size)).unwrap();
    let eng = engine();
    let mut req = Request::new(probe(&eng, &srv).await, &path);
    req.resume = Some(vec![(MB, size)]);
    eng.start(req).unwrap().wait().await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
}

// ---- Fertig trotz Abbruch, nichts doppelt ----

#[tokio::test(flavor = "multi_thread")]
async fn leere_restliste_laedt_nichts_neu() {
    for ranges in [true, false] {
        let size = MB;
        let mut cfg = Config::new(size);
        cfg.ranges = ranges;
        let srv = spawn(cfg).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(part_path(&path), inhalt(size)).unwrap();
        let eng = engine();
        let mut req = Request::new(probe(&eng, &srv).await, &path);
        req.resume = Some(vec![]);
        let before = anfragen(&srv);
        let d = eng.start(req).unwrap();
        assert_eq!(d.progress().done, size, "Range: {ranges}");
        d.wait().await.unwrap();
        assert_eq!(anfragen(&srv), before, "Range: {ranges}");
        assert_eq!(sha256_file(&path), expected_sha256(size));
    }
}

/// Leere Restliste, aber die Teildatei fehlt: dann muss neu geladen werden.
#[tokio::test(flavor = "multi_thread")]
async fn leere_restliste_ohne_datei_laedt_neu() {
    for ranges in [true, false] {
        let size = MB;
        let mut cfg = Config::new(size);
        cfg.ranges = ranges;
        let srv = spawn(cfg).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        let eng = engine();
        let mut req = Request::new(probe(&eng, &srv).await, &path);
        req.resume = Some(vec![]);
        eng.start(req).unwrap().wait().await.unwrap();
        assert_eq!(sha256_file(&path), expected_sha256(size));
    }
}

/// Ein Faden: `cancel` kommt sicher vor dem ersten Schritt des Downloads.
#[tokio::test]
async fn abbruch_nach_dem_letzten_byte_ist_trotzdem_fertig() {
    let size = MB;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    std::fs::write(part_path(&path), inhalt(size)).unwrap();
    let mut req = Request::new(info("http://127.0.0.1:9/file", Some(size), true), &path);
    req.resume = Some(vec![]);
    let d = engine().start(req).unwrap();
    d.cancel();
    d.wait().await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
}

/// Alle Bytes sind da, nur das Ende der Antwort fehlt noch.
#[tokio::test(flavor = "multi_thread")]
async fn abbruch_ohne_range_nach_dem_letzten_byte_ist_trotzdem_fertig() {
    let size = 100_000;
    let mut answer = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{size:x}\r\n").into_bytes();
    answer.extend(inhalt(size));
    answer.extend(b"\r\n");
    let (url, _) = stummer_server(answer).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    let d = engine().start(Request::new(info(&url, Some(size), false), &path)).unwrap();
    while d.progress().received < size {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    d.cancel();
    in_kurzer_zeit("Abbruch", d.wait()).await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
}

#[tokio::test(flavor = "multi_thread")]
async fn abbruch_wirkt_auch_im_tempolimit_sofort() {
    for (ranges, global) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut cfg = Config::new(4 * MB);
        cfg.ranges = ranges;
        let srv = spawn(cfg).await;
        let dir = tempfile::tempdir().unwrap();
        let eng = engine();
        let mut req = Request::new(probe(&eng, &srv).await, dir.path().join("a.bin"));
        if global {
            eng.global_limiter().set_rate(1);
        } else {
            req.limit_bps = 1;
        }
        let d = eng.start(req).unwrap();
        // Sobald Daten da sind, wartet die Verbindung im Limit: je Kilobyte eine Viertelstunde
        while d.progress().wire == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let t = Instant::now();
        d.cancel();
        let r = in_kurzer_zeit("Abbruch", d.wait()).await;
        assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    }
}

// ---- Server, der annimmt und schweigt ----

fn ungeduldig() -> Engine {
    Engine::new(EngineConfig { read_timeout: Duration::from_millis(200), ..Default::default() }).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn probe_wartet_nicht_ewig_auf_antwort() {
    let (url, _) = stummer_server(vec![]).await;
    let r = in_kurzer_zeit("Probe", ungeduldig().probe(&url, &Default::default())).await;
    assert!(matches!(r, Err(Error::Timeout)), "{r:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn download_wartet_nicht_ewig_auf_antwort() {
    for ranges in [true, false] {
        let (url, count) = stummer_server(vec![]).await;
        let dir = tempfile::tempdir().unwrap();
        let mut req = Request::new(info(&url, Some(MB), ranges), dir.path().join("a.bin"));
        req.connections = 1;
        let d = ungeduldig().start(req).unwrap();
        in_kurzer_zeit("Erneuter Versuch", async {
            while count.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        d.cancel();
        assert!(matches!(in_kurzer_zeit("Abbruch", d.wait()).await, Err(Error::Cancelled)));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn abbruch_waehrend_der_server_schweigt() {
    for ranges in [true, false] {
        let (url, count) = stummer_server(vec![]).await;
        let dir = tempfile::tempdir().unwrap();
        let d = engine().start(Request::new(info(&url, Some(MB), ranges), dir.path().join("a.bin"))).unwrap();
        while count.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        d.cancel();
        assert!(matches!(in_kurzer_zeit("Abbruch", d.wait()).await, Err(Error::Cancelled)));
    }
}

// ---- Bindung ----

/// Der Proxy laege sonst ausserhalb des VPN oder waere dort nicht erreichbar.
#[tokio::test(flavor = "multi_thread")]
async fn gebundene_verbindungen_umgehen_den_proxy() {
    let srv = spawn(Config::new(MB)).await;
    let (proxy, count) = stummer_server(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n".to_vec()).await;
    let eng = Engine::new(EngineConfig { proxy: Some(proxy), ..Default::default() }).unwrap();
    assert!(eng.probe(&srv.url("/file"), &Default::default()).await.is_err(), "Proxy nicht benutzt");
    assert_eq!(count.load(Ordering::SeqCst), 1);

    eng.set_bind(Some("127.0.0.1".parse().unwrap())).unwrap();
    eng.probe(&srv.url("/file"), &Default::default()).await.unwrap();
    assert!(eng.page_client().unwrap().get(srv.url("/file")).send().await.unwrap().status().is_success());
    assert_eq!(count.load(Ordering::SeqCst), 1, "Proxy trotz Bindung benutzt");
}

#[tokio::test(flavor = "multi_thread")]
async fn gesperrt_geht_nichts_hinaus() {
    let srv = spawn(Config::new(MB)).await;
    let eng = engine();
    let i = probe(&eng, &srv).await; // Verbindung liegt jetzt im Pool
    let before = anfragen(&srv);

    eng.block().unwrap();
    assert_eq!(eng.bind(), Some("192.0.2.1".parse().unwrap()));
    assert!(eng.probe(&srv.url("/file"), &Default::default()).await.is_err());
    // auch nicht ueber IPv6 oder den Seiten-Client
    let (v6, v6_count) = {
        let l = std::net::TcpListener::bind("[::1]:0");
        (l.as_ref().ok().map(|l| l.local_addr().unwrap()), l)
    };
    if let (Some(addr), Ok(l)) = (v6, v6_count) {
        assert!(eng.probe(&format!("http://{addr}/file"), &Default::default()).await.is_err());
        l.set_nonblocking(true).unwrap();
        assert!(l.accept().is_err(), "IPv6-Verbindung trotz Sperre");
    }
    assert!(eng.page_client().unwrap().get(srv.url("/file")).send().await.is_err());
    let dir = tempfile::tempdir().unwrap();
    let d = eng.start(Request::new(i, dir.path().join("a.bin"))).unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(d.progress().received, 0);
    drop(d);
    assert_eq!(anfragen(&srv), before, "Anfrage trotz Sperre");

    eng.set_bind(None).unwrap();
    probe(&eng, &srv).await;
}

/// Alte Verbindungen haengen noch an der alten Adresse und duerfen nicht weiterleben.
#[tokio::test(flavor = "multi_thread")]
async fn wechsel_der_bindung_verwirft_alte_verbindungen() {
    // Antwort ohne Inhalt: die Verbindung bleibt im Pool und wuerde wiederbenutzt
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/file", l.local_addr().unwrap());
    let count = Arc::new(AtomicUsize::new(0));
    let n = count.clone();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            n.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0; 4096];
                while matches!(s.read(&mut buf).await, Ok(1..)) {
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").await;
                }
            });
        }
    });
    let eng = engine();
    let ask = async || {
        eng.client().get(&url).send().await.unwrap().bytes().await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        count.load(Ordering::SeqCst)
    };
    assert_eq!((ask().await, ask().await), (1, 1), "Testaufbau: Pool wird nicht benutzt");
    let lo = Some("127.0.0.1".parse().unwrap());
    eng.set_bind(lo).unwrap();
    assert_eq!(ask().await, 2);
    // gleiche Adresse nach einer Sperre: ebenfalls frisch
    eng.block().unwrap();
    eng.set_bind(lo).unwrap();
    assert_eq!(ask().await, 3);
}

// ---- Fortschritt ----

#[tokio::test(flavor = "multi_thread")]
async fn fortschritt_ohne_segmentliste() {
    let mut cfg = Config::new(4 * MB);
    cfg.throttle_bps = Some(MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let eng = engine();
    let d = eng.start(Request::new(probe(&eng, &srv).await, dir.path().join("a.bin"))).unwrap();
    while d.progress().done == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let p = d.progress_with(false);
    assert!(p.segments.is_empty());
    assert!(p.done > 0 && p.total == Some(4 * MB));
    assert!(!d.progress().segments.is_empty());
}
