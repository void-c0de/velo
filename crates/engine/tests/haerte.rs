//! Stoerungen mitten im Laden: Abbrueche, Haenger, falsche Laengen, volle Platte.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use velo_engine::{Engine, EngineConfig, Error, Request, Step, part_path};
use velo_testserver::{Config, Fault, TestServer, expected_sha256, sha256_file, spawn};

const KB: u64 = 1 << 10;
const MB: u64 = 1 << 20;

fn ungeduldig() -> Engine {
    Engine::new(EngineConfig { read_timeout: Duration::from_millis(500), ..Default::default() }).unwrap()
}

async fn auftrag(eng: &Engine, srv: &TestServer, path: &Path, connections: usize) -> Request {
    let info = loop {
        // Auch die Abfrage vor dem Laden kann auf eine Stoerung treffen
        match eng.probe(&srv.url("/file"), &Default::default()).await {
            Ok(info) => break info,
            Err(Error::Throttled(_)) => {}
            Err(e) => panic!("{e}"),
        }
    };
    Request { connections, ..Request::new(info, path) }
}

async fn bald<T>(was: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f).await.unwrap_or_else(|_| panic!("{was} haengt"))
}

/// Ein Server, der jede Antwort nach einem Stueck abreisst, bringt trotzdem jedes Mal etwas:
/// Das darf nie als "zu oft vergeblich versucht" enden.
#[tokio::test(flavor = "multi_thread")]
async fn staendige_abbrueche_mit_fortschritt_sind_kein_fehlschlag() {
    let size = 3 * MB;
    let srv = spawn(Config { faults: vec![Fault::Drop(200 * KB)], ..Config::new(size) }).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    let eng = ungeduldig();
    let d = eng.start(auftrag(&eng, &srv, &path, 1).await).unwrap();
    bald("Download", d.wait()).await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
}

/// Alles durcheinander: Abbruch, Haenger, 429, 503, langsam, zu kurz, zu lang.
#[tokio::test(flavor = "multi_thread")]
async fn gemischte_stoerungen_ergeben_die_richtige_datei() {
    let size = 12 * MB + 345;
    let faults = vec![
        Fault::Drop(300 * KB),
        Fault::None,
        Fault::Status(429),
        Fault::Hang(100 * KB),
        Fault::Length(-70_000),
        Fault::Status(503),
        Fault::Slow(2 * MB),
        Fault::Length(5000),
        Fault::Hang(0),
        Fault::Drop(0),
        Fault::None,
    ];
    let srv = spawn(Config { faults, ..Config::new(size) }).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    let eng = ungeduldig();
    let d = eng.start(auftrag(&eng, &srv, &path, 6).await).unwrap();
    bald("Download", d.wait()).await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
    assert!(!part_path(&path).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn ohne_range_faengt_jede_stoerung_von_vorn_an() {
    let size = MB + 77;
    let faults = vec![
        Fault::None, // Abfrage
        Fault::Drop(300 * KB),
        Fault::Hang(200 * KB),
        Fault::Status(503),
        Fault::Length(-9),
        Fault::None,
    ];
    let srv = spawn(Config { faults, ranges: false, ..Config::new(size) }).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    let eng = ungeduldig();
    let d = eng.start(auftrag(&eng, &srv, &path, 4).await).unwrap();
    bald("Download", d.wait()).await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
}

/// Volle Platte: gleich aufhoeren, mit klarem Grund. Weiterladen brauchte nur Datenvolumen.
#[tokio::test(flavor = "multi_thread")]
async fn volle_platte_haelt_sofort_an_und_behaelt_das_geladene() {
    for ranges in [true, false] {
        let size = 8 * MB;
        let srv = spawn(Config { ranges, ..Config::new(size) }).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        let eng = ungeduldig();
        let (voll, vergeblich) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicUsize::new(0)));
        let (v, n, geschrieben) = (voll.clone(), vergeblich.clone(), AtomicUsize::new(0));
        eng.set_fault(move |s| {
            let Step::Write(len) = s else { return Ok(()) };
            let bisher = geschrieben.fetch_add(len, Ordering::SeqCst);
            if v.load(Ordering::SeqCst) && bisher as u64 >= 3 * MB {
                n.fetch_add(1, Ordering::SeqCst);
                return Err(ErrorKind::StorageFull.into());
            }
            Ok(())
        });
        let mut d = eng.start(auftrag(&eng, &srv, &path, 4).await).unwrap();
        let r = bald("Volle Platte", async {
            loop {
                if let Some(r) = d.try_result() {
                    return r;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        assert!(matches!(r, Err(Error::DiskFull)), "{r:?}");
        assert!(vergeblich.load(Ordering::SeqCst) <= 8, "versucht es weiter: {vergeblich:?}");
        assert!(!path.exists(), "unfertig unter dem richtigen Namen");
        // Platz geschaffen: Es geht dort weiter, wo es aufgehoert hat
        voll.store(false, Ordering::SeqCst);
        let rest = d.checkpoint().await.unwrap();
        assert_eq!(rest.is_some(), ranges);
        let done = d.progress().done;
        drop(d);
        srv.stats.bytes_sent.store(0, Ordering::SeqCst);
        let mut req = auftrag(&eng, &srv, &path, 4).await;
        req.resume = rest;
        bald("Fortsetzen", eng.start(req).unwrap().wait()).await.unwrap();
        assert_eq!(sha256_file(&path), expected_sha256(size));
        if ranges {
            assert!(done >= 2 * MB, "{done}");
            let neu = srv.stats.bytes_sent.load(Ordering::SeqCst);
            assert!(neu < size, "von vorn geladen: {neu}");
        }
    }
}

/// Einzelne Schreibfehler (Netzlaufwerk, Virenscanner) gehen vorueber: Das Stueck kommt noch einmal.
#[tokio::test(flavor = "multi_thread")]
async fn voruebergehende_schreibfehler_hinterlassen_keine_luecken() {
    let size = 6 * MB + 3;
    let srv = spawn(Config::new(size)).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    let eng = ungeduldig();
    let n = AtomicUsize::new(0);
    eng.set_fault(move |s| match s {
        Step::Write(_) if n.fetch_add(1, Ordering::SeqCst) % 4 == 1 => Err(ErrorKind::PermissionDenied.into()),
        _ => Ok(()),
    });
    let d = eng.start(auftrag(&eng, &srv, &path, 4).await).unwrap();
    bald("Download", d.wait()).await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
}

/// Bestaetigt die Platte das Schreiben nicht, bekommt die Datei ihren Namen nicht.
#[tokio::test(flavor = "multi_thread")]
async fn ohne_bestaetigung_der_platte_kein_fertiger_name() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    let eng = ungeduldig();
    eng.set_fault(|s| if matches!(s, Step::Sync) { Err(ErrorKind::Other.into()) } else { Ok(()) });
    let r = eng.start(auftrag(&eng, &srv, &path, 2).await).unwrap().wait().await;
    assert!(matches!(r, Err(Error::Sync(_))), "{r:?}");
    assert!(!path.exists() && part_path(&path).exists());
}
