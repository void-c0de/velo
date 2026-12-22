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
    let size = 3 * MB;
    let srv = spawn(limited(size, 2, MB)).await;
    let eng = engine(Duration::from_secs(1));
    let dir = tempfile::tempdir().unwrap();
    let info = probe(&eng, &srv).await;
    let paths: Vec<_> = (0..4).map(|i| dir.path().join(i.to_string())).collect();
    let all: Vec<_> = paths.iter().map(|p| start(&eng, &info, p, 8)).collect();
    for (d, p) in all.into_iter().zip(&paths) {
        finish(d, p, size).await;
    }
    assert!(eng.learned_limit(HOST).is_none_or(|l| l <= 2), "mehr gelernt, als der Server hergibt");
}
