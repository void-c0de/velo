//! Integrationstests: Engine gegen den lokalen Testserver.
//! Jeder Test prueft die SHA-256 des Ergebnisses gegen die Originaldatei.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use velo_engine::{Engine, EngineConfig, Error, Request};
use velo_testserver::{Config, expected_sha256, sha256_file, spawn};

const MB: u64 = 1 << 20;

fn engine() -> Engine {
    Engine::new(EngineConfig::default()).unwrap()
}

async fn download(
    eng: &Engine,
    url: &str,
    dir: &tempfile::TempDir,
    conns: usize,
) -> (std::path::PathBuf, velo_engine::Result<()>, usize, u64) {
    let info = eng.probe(url, &Default::default()).await.unwrap();
    let path = dir.path().join(&info.filename);
    let mut req = Request::new(info, &path);
    req.connections = conns;
    req.min_split = 64 * 1024;
    let d = eng.start(req).unwrap();
    let r = tokio::time::timeout(Duration::from_secs(60), async {
        while !d.is_finished() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let wire = d.progress().wire;
        (d.peak_connections(), wire, d.wait().await)
    })
    .await
    .expect("Download haengt");
    (path, r.2, r.0, r.1)
}

#[tokio::test(flavor = "multi_thread")]
async fn probe_liest_groesse_name_und_redirect() {
    let mut cfg = Config::new(3 * MB + 17);
    cfg.filename = Some("Größe & Test.bin".into());
    let srv = spawn(cfg).await;
    let info = engine().probe(&srv.url("/redirect2"), &Default::default()).await.unwrap();
    assert_eq!(info.size, Some(3 * MB + 17));
    assert!(info.ranges);
    assert_eq!(info.filename, "Größe & Test.bin");
    assert!(info.final_url.ends_with("/file"), "{}", info.final_url);
    assert_eq!(info.etag.as_deref(), Some("\"v1\""));
}

#[tokio::test(flavor = "multi_thread")]
async fn acht_verbindungen_korrekte_datei() {
    let size = 6 * MB + 12345; // absichtlich keine runde Zahl
    let mut cfg = Config::new(size);
    cfg.throttle_bps = Some(8 * MB); // pro Verbindung, damit alle 8 wirklich parallel laufen
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let (path, r, _, _) = download(&engine(), &srv.url("/file"), &dir, 8).await;
    r.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
    let peak = srv.stats.peak_active.load(Ordering::SeqCst);
    println!("Server: max. {peak} gleichzeitig, {} Anfragen", srv.stats.requests.load(Ordering::SeqCst));
    assert!(peak >= 8, "nur {peak} Verbindungen gleichzeitig");
}

#[tokio::test(flavor = "multi_thread")]
async fn abgebrochene_verbindungen_werden_fortgesetzt() {
    // Jede Teilung kostet etwas, das schon unterwegs war (auch ohne Abbruch). Bei einer kleinen
    // Datei ueberdeckt das die Abbrueche.
    let size = 32 * MB;
    let mut cfg = Config::new(size);
    cfg.drops = 40;
    cfg.drop_after = 300 * 1024;
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let (path, r, _, wire) = download(&engine(), &srv.url("/file"), &dir, 6).await;
    r.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
    // Nur Fehlendes nachladen: max. 5 % Netz-Overhead (gemessen beim Client; der
    // Server-Zaehler enthaelt auch Daten, die in Puffern hingen und nie ankamen)
    println!("vom Netz empfangen: {wire} fuer {size}");
    assert!(wire < size + size / 20, "{wire} Bytes empfangen fuer {size}");
}

#[tokio::test(flavor = "multi_thread")]
async fn server_ohne_range_eine_verbindung() {
    let size = 2 * MB + 1;
    let mut cfg = Config::new(size);
    cfg.ranges = false;
    let srv = spawn(cfg).await;
    let eng = engine();
    let dir = tempfile::tempdir().unwrap();
    let info = eng.probe(&srv.url("/file"), &Default::default()).await.unwrap();
    assert!(!info.ranges);
    // Die Probe beendet ihre Verbindung vorzeitig; erst danach messen
    while srv.stats.active.load(Ordering::SeqCst) > 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    srv.stats.peak_active.store(0, Ordering::SeqCst);
    let path = dir.path().join("nr.bin");
    let mut req = Request::new(info, &path);
    req.connections = 8;
    let d = eng.start(req).unwrap();
    let peak = d.peak_connections();
    d.wait().await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
    assert!(peak <= 1);
    assert_eq!(srv.stats.peak_active.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn segmentierung_vervielfacht_durchsatz_bei_drosselung_pro_verbindung() {
    let size = 4 * MB;
    let mut cfg = Config::new(size);
    cfg.throttle_bps = Some(2 * MB); // pro Verbindung
    let srv = spawn(cfg).await;
    let eng = engine();

    let d1 = tempfile::tempdir().unwrap();
    let t = Instant::now();
    let (p1, r1, _, _) = download(&eng, &srv.url("/file"), &d1, 1).await;
    r1.unwrap();
    let one = t.elapsed().as_secs_f64();

    let d8 = tempfile::tempdir().unwrap();
    let t = Instant::now();
    let (p8, r8, _, _) = download(&eng, &srv.url("/file"), &d8, 8).await;
    r8.unwrap();
    let eight = t.elapsed().as_secs_f64();

    assert_eq!(sha256_file(&p1), expected_sha256(size));
    assert_eq!(sha256_file(&p8), expected_sha256(size));
    let speedup = one / eight;
    println!("1 Verbindung: {one:.2} s, 8 Verbindungen: {eight:.2} s, Faktor {speedup:.1}x");
    assert!(speedup >= 6.0, "nur Faktor {speedup:.1}x");
}

#[tokio::test(flavor = "multi_thread")]
async fn verbindungslimit_wird_gelernt() {
    let size = 4 * MB;
    let mut cfg = Config::new(size);
    cfg.max_conns = Some(3);
    cfg.throttle_bps = Some(4 * MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let eng = engine();
    let (path, r, _, _) = download(&eng, &srv.url("/file"), &dir, 8).await;
    r.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
    assert!(srv.stats.rejected.load(Ordering::SeqCst) > 0, "Server haette ablehnen muessen");
    let first_wave = srv.stats.rejected.load(Ordering::SeqCst);
    let learned = eng.learned_limit("127.0.0.1").expect("kein Limit gelernt");
    assert_eq!(learned, 3, "gelerntes Limit {learned}");

    // Zweiter Download zum selben Host startet direkt mit dem gelernten Limit: keine
    // Anlauf-Welle mehr. Einzelne Ablehnungen beim Segmentwechsel (Server gibt den Platz
    // minimal spaeter frei) sind erlaubt und duerfen das Limit nicht senken.
    let dir2 = tempfile::tempdir().unwrap();
    let (p2, r2, peak2, _) = download(&eng, &srv.url("/file"), &dir2, 8).await;
    r2.unwrap();
    assert_eq!(sha256_file(&p2), expected_sha256(size));
    assert!(peak2 <= 3, "zweiter Download oeffnete {peak2} Verbindungen");
    let again = srv.stats.rejected.load(Ordering::SeqCst) - first_wave;
    assert!(again <= 2, "{again} Ablehnungen im zweiten Download (erste Welle: {first_wave})");
    assert_eq!(eng.learned_limit("127.0.0.1"), Some(3), "Limit nachtraeglich gesenkt");
}

#[tokio::test(flavor = "multi_thread")]
async fn kurzes_429_beim_segmentwechsel_senkt_limit_nicht() {
    // Nachgestellt nach Hetzner: max. 3 Plaetze, ein Platz wird erst 150 ms nach
    // Antwortende frei. Velo darf deshalb nicht unter 3 Verbindungen fallen.
    let size = 24 * MB;
    let mut cfg = Config::new(size);
    cfg.max_conns = Some(3);
    cfg.release_delay = Some(Duration::from_millis(150));
    cfg.throttle_bps = Some(4 * MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let eng = engine();
    let info = eng.probe(&srv.url("/file"), &Default::default()).await.unwrap();
    // Probe-Platz freigeben lassen
    tokio::time::sleep(Duration::from_millis(250)).await;
    let path = dir.path().join("f.bin");
    let mut req = Request::new(info, &path);
    req.min_split = 256 * 1024; // viele Segmentwechsel erzwingen
    let mut d = eng.start(req).unwrap();
    let mut min_mid = usize::MAX;
    let t0 = std::time::Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let p = d.progress();
        // mittlerer Teil: Anlauf und Ende (Segmente gehen aus) ausklammern
        if p.done > size / 5 && p.done < size * 3 / 5 {
            min_mid = min_mid.min(p.connections);
        }
        if let Some(r) = d.try_result() {
            r.unwrap();
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "haengt");
    }
    assert_eq!(sha256_file(&path), expected_sha256(size));
    assert_eq!(eng.learned_limit("127.0.0.1"), Some(3), "Limit falsch gelernt");
    assert!(min_mid >= 2, "mitten im Download auf {min_mid} Verbindung(en) gefallen");
}

#[tokio::test(flavor = "multi_thread")]
async fn abbrechen_und_vom_checkpoint_fortsetzen() {
    let size = 12 * MB;
    let mut cfg = Config::new(size);
    cfg.throttle_bps = Some(MB); // 8 Verbindungen ≈ 1,5 s gesamt
    let srv = spawn(cfg).await;
    let eng = engine();
    let dir = tempfile::tempdir().unwrap();

    let info = eng.probe(&srv.url("/file"), &Default::default()).await.unwrap();
    let path = dir.path().join("teil.bin");
    let mut req = Request::new(info.clone(), &path);
    req.min_split = 64 * 1024;
    let d = eng.start(req).unwrap();
    // bis etwa 40 % laufen lassen
    while d.progress().done < size * 2 / 5 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    d.cancel();
    let cp = d.checkpoint().await.unwrap().expect("Server kann fortsetzen");
    let done_before = d.progress().done;
    let res = d.wait().await;
    assert!(matches!(res, Err(Error::Cancelled)), "Ergebnis nach Abbruch: {res:?}");
    let missing: u64 = cp.iter().map(|(a, b)| b - a).sum();
    assert!(missing < size && missing > 0);

    let info2 = eng.probe(&srv.url("/file"), &Default::default()).await.unwrap();
    assert!(info2.same_file_as(&info));
    let mut req = Request::new(info2, &path);
    req.min_split = 64 * 1024;
    req.resume = Some(cp);
    let d2 = eng.start(req).unwrap();
    while !d2.is_finished() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let resent = d2.progress().wire;
    d2.wait().await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
    println!("vor Abbruch: {done_before} Bytes, nach Fortsetzen erneut geladen: {resent} von {size}");
    assert!(resent <= missing + 64 * 1024, "zu viel erneut geladen: {resent} > {missing}");
}

#[tokio::test(flavor = "multi_thread")]
async fn geaenderte_serverdatei_wird_erkannt() {
    let size = 4 * MB;
    let mut cfg = Config::new(size);
    cfg.etag = "\"v2\"".into();
    let srv = spawn(cfg).await;
    let eng = engine();
    let dir = tempfile::tempdir().unwrap();
    let mut info = eng.probe(&srv.url("/file"), &Default::default()).await.unwrap();
    info.etag = Some("\"v1\"".into()); // als waere es aus einem frueheren Lauf gespeichert
    let path = dir.path().join("x.bin");
    std::fs::write(&path, vec![0u8; size as usize]).unwrap();
    let mut req = Request::new(info, &path);
    req.resume = Some(vec![(MB, size)]);
    let r = eng.start(req).unwrap().wait().await;
    assert!(matches!(r, Err(Error::Changed)), "{r:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn speedlimit_pro_download() {
    let size = 2 * MB;
    let srv = spawn(Config::new(size)).await;
    let eng = engine();
    let dir = tempfile::tempdir().unwrap();
    let info = eng.probe(&srv.url("/file"), &Default::default()).await.unwrap();
    let mut req = Request::new(info, dir.path().join("l.bin"));
    req.limit_bps = 2 * MB; // 2 MB bei 2 MB/s ≈ 1 s
    let t = Instant::now();
    eng.start(req).unwrap().wait().await.unwrap();
    let secs = t.elapsed().as_secs_f64();
    println!("begrenzter Download: {secs:.2} s");
    assert!((0.6..2.0).contains(&secs), "{secs} s");
}

/// Windows fuellt sonst alles vor der ersten weit hinten geschriebenen Stelle mit Nullen. Bei
/// grossen Dateien steht dann der ganze PC, und Velo laesst sich nicht einmal beenden.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn grosse_dateien_werden_nicht_mit_nullen_vorgefuellt() {
    use std::os::windows::fs::MetadataExt;
    let mut cfg = Config::new(20 * MB);
    cfg.throttle_bps = Some(MB);
    let srv = spawn(cfg).await;
    let eng = engine();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gross.bin");
    let info = eng.probe(&srv.url("/file"), &Default::default()).await.unwrap();
    let dl = eng.start(Request::new(info, &path)).unwrap();
    let attributes = std::fs::metadata(velo_engine::part_path(&path)).unwrap().file_attributes();
    dl.cancel();
    let _ = dl.wait().await;
    assert_ne!(attributes & 0x200, 0, "Datei ist nicht als duenn besetzt markiert");
}

#[tokio::test(flavor = "multi_thread")]
async fn bindung_an_schnittstelle_kein_stiller_rueckfall() {
    let size = 2 * MB;
    let srv = spawn(Config::new(size)).await;
    let eng = engine();

    // An eine IP gebunden, die es auf diesem Rechner nicht gibt (TEST-NET, RFC 5737):
    // muss scheitern statt ueber die normale Leitung zu laden (Kill-Switch).
    eng.set_bind(Some("192.0.2.77".parse().unwrap())).unwrap();
    assert_eq!(eng.bind(), Some("192.0.2.77".parse().unwrap()));
    let r = eng.probe(&srv.url("/file"), &Default::default()).await;
    assert!(r.is_err(), "Probe lief trotz fehlender Schnittstelle: {r:?}");
    assert_eq!(srv.stats.requests.load(Ordering::SeqCst), 0, "Anfrage kam am Server an");

    // An eine vorhandene Adresse gebunden: funktioniert
    eng.set_bind(Some("127.0.0.1".parse().unwrap())).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (path, r, _, _) = download(&eng, &srv.url("/file"), &dir, 4).await;
    r.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));

    // Bindung aufheben
    eng.set_bind(None).unwrap();
    assert_eq!(eng.bind(), None);
    assert!(eng.probe(&srv.url("/file"), &Default::default()).await.is_ok());
}
