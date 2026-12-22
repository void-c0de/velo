//! Gelerntes Verbindungslimit, wenn mehrere Downloads denselben Server nutzen.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use velo_engine::{Download, Engine, EngineConfig, ProbeInfo, Request};
use velo_testserver::{Config, TestServer, expected_sha256, sha256_file, spawn};

const MB: u64 = 1 << 20;
const HOST: &str = "127.0.0.1";

fn engine(relearn: Duration) -> Engine {
    Engine::new(EngineConfig { relearn, ..Default::default() }).unwrap()
}

/// Server mit `max` Plaetzen, jede Verbindung bekommt `bps`
fn limited(size: u64, max: usize, bps: u64) -> Config {
    let mut cfg = Config::new(size);
    cfg.max_conns = Some(max);
    cfg.throttle_bps = Some(bps);
    cfg
}

async fn probe(eng: &Engine, srv: &TestServer) -> ProbeInfo {
    let info = eng.probe(&srv.url("/file"), &Default::default()).await.unwrap();
    until("Probe gibt den Platz frei", || srv.stats.active.load(Ordering::SeqCst) == 0).await;
    info
}

fn start(eng: &Engine, info: &ProbeInfo, path: &Path, conns: usize) -> Download {
    let mut req = Request::new(info.clone(), path);
    req.connections = conns;
    req.min_split = 64 * 1024;
    eng.start(req).unwrap()
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let t = Instant::now();
    while !ok() {
        assert!(t.elapsed() < Duration::from_secs(30), "kommt nicht: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn finish(d: Download, path: &Path, size: u64) {
    tokio::time::timeout(Duration::from_secs(60), d.wait()).await.expect("haengt").unwrap();
    assert_eq!(sha256_file(path), expected_sha256(size));
}

#[tokio::test(flavor = "multi_thread")]
async fn komplett_abgelehnter_download_lernt_kein_limit() {
    let size = 6 * MB;
    let srv = spawn(limited(size, 3, MB)).await;
    let eng = engine(Duration::from_secs(600));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;

    // A belegt genau alle Plaetze und wird selbst nie abgelehnt
    let (pa, pb, pc) = (dir.path().join("a"), dir.path().join("b"), dir.path().join("c"));
    let a = start(&eng, &info, &pa, 3);
    until("A belegt alle Plaetze", || srv.stats.active.load(Ordering::SeqCst) == 3).await;
    let b = start(&eng, &info, &pb, 8);
    until("B wird abgelehnt", || srv.stats.rejected.load(Ordering::SeqCst) >= 8).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!a.is_finished(), "A ist zu frueh fertig, der Test misst nichts");
    assert_eq!(eng.learned_limit(HOST), None, "aus lauter Ablehnungen gelernt");
    finish(a, &pa, size).await;
    finish(b, &pb, size).await;

    // Danach laeuft es wieder mit allem, was der Server hergibt
    let c = start(&eng, &info, &pc, 8);
    until("C nutzt alle Plaetze", || srv.stats.active.load(Ordering::SeqCst) >= 3 || c.is_finished()).await;
    assert!(!c.is_finished(), "C kam nie auf drei Verbindungen");
    finish(c, &pc, size).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn laufender_download_tastet_sich_wieder_hoch() {
    let size = 24 * MB;
    let srv = spawn(limited(size, 1, MB)).await;
    let eng = engine(Duration::from_secs(1));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;
    let path = dir.path().join("a");
    let d = start(&eng, &info, &path, 4);
    until("Limit 1 gelernt", || eng.learned_limit(HOST) == Some(1)).await;

    srv.set(limited(size, 100, MB));
    until("alle vier Verbindungen", || d.progress().connections == 4 || d.is_finished()).await;
    assert!(!d.is_finished(), "blieb bei zu wenigen Verbindungen");
    // Beim Server gemessen waeren es mehr: Er zaehlt eine eben beendete Antwort noch kurz mit
    assert_eq!(d.peak_connections(), 4, "mehr Verbindungen als gewuenscht");
    finish(d, &path, size).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn echtes_limit_wird_beim_hochtasten_nicht_ueberschuettet() {
    let size = 16 * MB;
    let srv = spawn(limited(size, 3, MB)).await;
    let eng = engine(Duration::from_secs(1));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;
    let path = dir.path().join("a");
    let d = start(&eng, &info, &path, 16);
    until("Limit gelernt", || eng.learned_limit(HOST) == Some(3)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let before = srv.stats.rejected.load(Ordering::SeqCst);
    let t = Instant::now();
    finish(d, &path, size).await;
    let tries = srv.stats.rejected.load(Ordering::SeqCst) - before;
    let secs = t.elapsed().as_secs() as usize;
    println!("{tries} Ablehnungen in {secs} s");
    // Eine Verbindung mehr je Frist, dazu einzelne beim Segmentwechsel
    assert!((1..=secs + 3).contains(&tries), "{tries} Ablehnungen in {secs} s");
    assert_eq!(eng.learned_limit(HOST), Some(3));
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_teilen_sich_die_plaetze() {
    let size = 24 * MB;
    let srv = spawn(limited(size, 4, MB)).await;
    let eng = engine(Duration::from_secs(600));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;
    let (pa, pb) = (dir.path().join("a"), dir.path().join("b"));
    let a = start(&eng, &info, &pa, 8);
    until("Limit gelernt", || eng.learned_limit(HOST) == Some(4)).await;
    let b = start(&eng, &info, &pb, 8);
    let both = |a: &Download, b: &Download| (a.progress().connections, b.progress().connections);
    until("je zwei Verbindungen", || both(&a, &b) == (2, 2) || a.is_finished()).await;
    assert!(!a.is_finished(), "A gab keine Plaetze ab");

    // A hoert auf: B uebernimmt dessen Plaetze
    a.cancel();
    until("B nutzt alle Plaetze", || b.progress().connections == 4 || b.is_finished()).await;
    assert!(!b.is_finished(), "B blieb bei seinem Anteil");
    let _ = a.wait().await;
    finish(b, &pb, size).await;
    assert_eq!(eng.learned_limit(HOST), Some(4));
}

#[tokio::test(flavor = "multi_thread")]
async fn mehr_downloads_als_plaetze_kommen_alle_an() {
    // Liest Velo langsam, gibt der Server Plaetze frei, die Velo noch mitzaehlt: Der Rest liegt
    // schon im Puffer.
    for slow in [false, true] {
        let size = 3 * MB;
        let srv = spawn(limited(size, 2, if slow { 64 * MB } else { MB })).await;
        let eng = engine(Duration::from_secs(1));
        let dir = tempfile::tempdir().unwrap();
        let info = probe(&eng, &srv).await;
        let paths: Vec<_> = (0..4).map(|i| dir.path().join(i.to_string())).collect();
        let all: Vec<_> = paths.iter().map(|p| start(&eng, &info, p, 8)).collect();
        if slow {
            all.iter().for_each(|d| d.set_limit(MB));
        }
        for (d, p) in all.into_iter().zip(&paths) {
            finish(d, p, size).await;
        }
        let (known, most) = (eng.learned_limit(HOST), srv.stats.peak_active.load(Ordering::SeqCst));
        println!("langsam {slow}: gelernt {known:?}, bedient hoechstens {most}");

        // Hat Velo dabei zu viel gelernt, stellt schon der naechste Download das richtig und
        // laedt mit allem, was der Server hergibt.
        let size = 12 * MB;
        srv.set(limited(size, 2, MB));
        let info = probe(&eng, &srv).await;
        let path = dir.path().join("danach");
        let t = Instant::now();
        let d = start(&eng, &info, &path, 8);
        let right = || eng.learned_limit(HOST) == Some(2) && srv.stats.active.load(Ordering::SeqCst) == 2;
        until("das Limit stimmt wieder", || right() || d.is_finished()).await;
        println!("  stimmt nach {:?}", t.elapsed());
        assert!(!d.is_finished(), "mehr gelernt, als der Server hergibt: {:?}", eng.learned_limit(HOST));
        d.cancel();
        let _ = d.wait().await;
    }
}

/// Viele Hoster begrenzen pro Datei. Dann helfen mehr Dateien gleichzeitig (`core/auto.rs`).
#[tokio::test(flavor = "multi_thread")]
async fn limit_pro_datei_gilt_nicht_fuer_alle_zusammen() {
    let mut cfg = limited(24 * MB, 1, MB);
    cfg.max_conns = None;
    cfg.max_per_file = Some(4);
    let srv = spawn(cfg).await;
    let eng = engine(Duration::from_secs(600));
    let dir = tempfile::tempdir().unwrap();
    let mut all = vec![];
    for i in 0..4 {
        let info = eng.probe(&srv.url(&format!("/file?{i}")), &Default::default()).await.unwrap();
        all.push(start(&eng, &info, &dir.path().join(i.to_string()), 8));
        if i == 0 {
            until("Limit gelernt", || eng.learned_limit(HOST) == Some(4)).await;
        }
    }
    until("je vier Verbindungen", || {
        all.iter().all(|d| d.progress().connections == 4) || all.iter().any(|d| d.is_finished())
    })
    .await;
    assert!(!all.iter().any(|d| d.is_finished()), "die Downloads teilten sich vier Verbindungen");
}

/// A belegt alle Plaetze und wurde nie abgelehnt. B darf trotzdem nicht verhungern.
#[tokio::test(flavor = "multi_thread")]
async fn voller_server_gibt_dem_zweiten_download_plaetze_ab() {
    let srv = spawn(limited(64 * MB, 4, MB)).await;
    let eng = engine(Duration::from_secs(600));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;
    let a = start(&eng, &info, &dir.path().join("a"), 4);
    until("A belegt alle Plaetze", || srv.stats.active.load(Ordering::SeqCst) == 4).await;
    let b = start(&eng, &info, &dir.path().join("b"), 8);
    until("je zwei Verbindungen", || {
        (a.progress().connections, b.progress().connections) == (2, 2) && b.progress().done > 0 || a.is_finished()
    })
    .await;
    assert!(!a.is_finished(), "A gab nichts ab");
}

/// Pausieren und gleich fortsetzen: Der Server zaehlt drei alte Verbindungen noch kurz mit.
#[tokio::test(flavor = "multi_thread")]
async fn alte_verbindungen_beim_server_senken_das_limit_nicht() {
    let mut cfg = limited(40 * MB, 4, MB);
    cfg.release_delay = Some(Duration::from_millis(1500));
    let srv = spawn(cfg).await;
    let eng = engine(Duration::from_secs(600));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;
    let path = dir.path().join("a");
    let a = start(&eng, &info, &path, 8);
    until("Limit gelernt", || eng.learned_limit(HOST) == Some(4)).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    srv.set(limited(40 * MB, 5, MB)); // ein Platz ist schon frei
    a.cancel();
    let _ = a.wait().await;

    let a = start(&eng, &info, &path, 8);
    until("alle vier laden", || {
        a.progress().connections == 4 && srv.stats.active.load(Ordering::SeqCst) == 4 || a.is_finished()
    })
    .await;
    assert!(!a.is_finished(), "blieb bei zu wenigen Verbindungen");
    assert_eq!(eng.learned_limit(HOST), Some(4));
}

/// Mit Tempolimit liest Velo noch aus dem Puffer, wenn der Server den Platz laengst neu
/// vergeben hat, und zaehlt so zu viele. Danach darf trotzdem niemand leer ausgehen.
#[tokio::test(flavor = "multi_thread")]
async fn zu_hoch_gezaehlt_laesst_keinen_verhungern() {
    let size = 12 * MB; // die Stuecke passen in die Puffer
    let mut cfg = Config::new(size);
    cfg.max_conns = Some(2);
    let srv = spawn(cfg).await;
    let eng = engine(Duration::from_secs(600));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;
    let slow: Vec<_> = (0..4)
        .map(|i| {
            let mut req = Request::new(info.clone(), dir.path().join(i.to_string()));
            req.limit_bps = MB;
            eng.start(req).unwrap()
        })
        .collect();
    tokio::time::sleep(Duration::from_secs(6)).await;
    println!("gelernt: {:?}", eng.learned_limit(HOST));

    srv.set(limited(size, 2, 64 * 1024));
    let e = start(&eng, &info, &dir.path().join("e"), 8);
    slow.iter().for_each(|d| d.cancel());
    until("E hat beide Plaetze", || srv.stats.active.load(Ordering::SeqCst) == 2 && e.progress().connections >= 2).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let f = start(&eng, &info, &dir.path().join("f"), 8);
    until("F laedt", || f.progress().done > 0 || f.is_finished()).await;
    assert!(!f.is_finished(), "F bekam keinen Platz");
}

/// Drei Downloads streiten sich um vier Plaetze, keiner bekommt viele. Daraus darf fuer den
/// letzten danach keine Grenze werden.
#[tokio::test(flavor = "multi_thread")]
async fn limit_aus_dem_gedraenge_gilt_danach_nicht_mehr() {
    let srv = spawn(limited(64 * MB, 4, MB)).await;
    let eng = engine(Duration::from_secs(600));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;
    let mut all: Vec<_> = (0..3).map(|i| start(&eng, &info, &dir.path().join(i.to_string()), 8)).collect();
    until("alle laden", || all.iter().all(|d| d.progress().done > 0)).await;
    let last = all.remove(0);
    drop(all);
    until("alle vier Plaetze", || {
        last.progress().connections == 4 && srv.stats.active.load(Ordering::SeqCst) == 4 || last.is_finished()
    })
    .await;
    assert!(!last.is_finished(), "blieb bei zu wenigen Verbindungen");
}

/// Der Server zaehlt die Verbindungen eines beendeten Downloads noch kurz mit. Der andere darf
/// deshalb nicht lange bei einer Verbindung bleiben.
#[tokio::test(flavor = "multi_thread")]
async fn nach_dem_ende_eines_anderen_bleibt_keiner_bei_einer_verbindung() {
    let mut cfg = limited(64 * MB, 2, MB);
    cfg.release_delay = Some(Duration::from_millis(1500));
    let srv = spawn(cfg).await;
    let eng = engine(Duration::from_secs(60));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;
    let a = start(&eng, &info, &dir.path().join("a"), 1);
    let b = start(&eng, &info, &dir.path().join("b"), 8);
    until("beide laden", || a.progress().done > 0 && b.progress().done > 0).await;
    until("B wird abgelehnt", || srv.stats.rejected.load(Ordering::SeqCst) > 0).await;
    a.cancel();
    until("B bekommt den Platz von A", || b.progress().connections == 2 || b.is_finished()).await;
    assert!(!b.is_finished(), "B blieb bei einer Verbindung");
}

/// Der zweite fragt erst an, wenn der erste schon alle Plaetze hat: Auch dafuer gibt der einen ab.
#[tokio::test(flavor = "multi_thread")]
async fn voller_server_beantwortet_auch_die_erste_anfrage() {
    let size = 24 * MB;
    let srv = spawn(limited(size, 4, MB)).await;
    let eng = engine(Duration::from_secs(600));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;
    let (pa, pb) = (dir.path().join("a"), dir.path().join("b"));
    let a = start(&eng, &info, &pa, 4);
    until("A belegt alle Plaetze", || srv.stats.active.load(Ordering::SeqCst) == 4).await;

    let info = eng.probe(&srv.url("/file?b"), &Default::default()).await.expect("abgelehnt");
    let b = start(&eng, &info, &pb, 4);
    until("beide laden", || a.progress().connections == 2 && b.progress().connections == 2 || a.is_finished()).await;
    assert!(!a.is_finished(), "B kam nicht zum Zug");
    finish(a, &pa, size).await;
    finish(b, &pb, size).await;
}

/// Kommt der zweite nach der Anfrage doch nicht, laedt der erste bald wieder mit allem.
#[tokio::test(flavor = "multi_thread")]
async fn nach_einer_blossen_anfrage_gehoert_wieder_alles_dem_ersten() {
    let size = 40 * MB;
    let srv = spawn(limited(size, 3, MB)).await;
    let eng = engine(Duration::from_secs(600));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;
    let pa = dir.path().join("a");
    let a = start(&eng, &info, &pa, 3);
    until("A belegt alle Plaetze", || srv.stats.active.load(Ordering::SeqCst) == 3).await;
    eng.probe(&srv.url("/file?b"), &Default::default()).await.expect("abgelehnt");
    until("A gibt ab", || a.progress().connections == 2).await;
    until("A hat wieder alle", || a.progress().connections == 3 || a.is_finished()).await;
    assert!(!a.is_finished());
    a.cancel();
}

/// Eine einzige Verbindung kann niemand abgeben: Der Fehler sagt, dass Velo selbst sie belegt.
#[tokio::test(flavor = "multi_thread")]
async fn einziger_platz_belegt_nennt_velo_selbst_als_grund() {
    let srv = spawn(limited(6 * MB, 1, MB)).await;
    let eng = engine(Duration::from_secs(600));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;
    let a = start(&eng, &info, &dir.path().join("a"), 1);
    until("A laedt", || srv.stats.active.load(Ordering::SeqCst) == 1).await;
    let e = eng.probe(&srv.url("/file?b"), &Default::default()).await.unwrap_err();
    assert!(e.is_throttle() && e.is_crowded(), "{e:?}");
    drop(a);
    srv.set(limited(MB, 0, MB));
    until("A ist weg", || srv.stats.active.load(Ordering::SeqCst) == 0).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let e = eng.probe(&srv.url("/file?b"), &Default::default()).await.unwrap_err();
    assert!(e.is_throttle() && !e.is_crowded(), "{e:?}");
}

/// Zwei Downloads, die sich vier Plaetze teilen. Der Server gibt jeden erst nach `linger` frei.
async fn two_downloads(eng: &Engine, dir: &Path, linger: u64) -> (TestServer, Download, Download) {
    let mut cfg = limited(200 * MB, 4, MB);
    cfg.release_delay = Some(Duration::from_millis(linger));
    let srv = spawn(cfg).await;
    let info = probe(eng, &srv).await;
    let (a, b) = (start(eng, &info, &dir.join("a"), 2), start(eng, &info, &dir.join("b"), 2));
    until("je zwei Verbindungen", || a.progress().connections == 2 && b.progress().connections == 2).await;
    (srv, a, b)
}

/// Der LinkGrabber fragt nur an. Danach laden die Downloads wieder wie vorher, nicht erst, wenn
/// das gelernte Limit nach zehn Minuten verfaellt.
#[tokio::test(flavor = "multi_thread")]
async fn blosse_anfrage_hinterlaesst_kein_niedrigeres_limit() {
    let eng = engine(Duration::from_secs(600));
    let dir = tempfile::tempdir().unwrap();
    let (srv, a, b) = two_downloads(&eng, dir.path(), 1500).await;
    let r = eng.probe(&srv.url("/file?c"), &Default::default()).await;
    println!("Anfrage: {:?}, danach {} + {}", r.is_ok(), a.progress().connections, b.progress().connections);
    // Der Platz bleibt nach der Anfrage noch fuenf Sekunden frei
    tokio::time::sleep(Duration::from_secs(6)).await;
    until("beide wieder mit zwei", || a.progress().connections == 2 && b.progress().connections == 2).await;
}

/// Viele Links auf einmal pruefen: Haben die Downloads schon Platz gemacht, warten auch die
/// naechsten Anfragen kurz, statt nach einer einzigen Ablehnung aufzugeben.
#[tokio::test(flavor = "multi_thread")]
async fn viele_anfragen_kommen_neben_laufenden_downloads_durch() {
    let eng = std::sync::Arc::new(engine(Duration::from_secs(600)));
    let dir = tempfile::tempdir().unwrap();
    let (srv, a, b) = two_downloads(&eng, dir.path(), 300).await;
    let next = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut tasks = vec![];
    for _ in 0..8 {
        let (eng, next, url) = (eng.clone(), next.clone(), srv.url("/file?"));
        tasks.push(tokio::spawn(async move {
            let mut ok = 0;
            loop {
                let n = next.fetch_add(1, Ordering::SeqCst);
                if n >= 60 {
                    return ok;
                }
                ok += usize::from(eng.probe(&format!("{url}{n}"), &Default::default()).await.is_ok());
            }
        }));
    }
    let t = Instant::now();
    let mut ok = 0;
    for t in tasks {
        ok += t.await.unwrap();
    }
    println!("{ok} von 60 in {:?}", t.elapsed());
    assert!(ok >= 35, "nur {ok} von 60 Links beantwortet");
    tokio::time::sleep(Duration::from_secs(6)).await;
    until("beide wieder mit zwei", || a.progress().connections == 2 && b.progress().connections == 2).await;
}
