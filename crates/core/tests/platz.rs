//! Voller Datentraeger: warten statt scheitern, pro Laufwerk gerechnet, ohne den Server zu fragen.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::Duration;

use velo_core::{AddOptions, Manager, RESERVE, Settings, State, drive};
use velo_engine::Step;
use velo_testserver::{Config, expected_sha256, sha256_file, spawn};

const MB: u64 = 1 << 20;

fn open(dir: &Path, frei: u64) -> (Manager, Arc<AtomicU64>) {
    let s = Settings { max_parallel: 3, auto_parallel: false, connections: 2, ..Settings::new(dir.to_path_buf()) };
    let m = Manager::open(&dir.join("velo.db"), s).unwrap();
    let frei = Arc::new(AtomicU64::new(frei));
    let f = frei.clone();
    m.set_free_space(move |_| Some(f.load(SeqCst)));
    (m, frei)
}

fn start() -> AddOptions {
    AddOptions { start: true, ..Default::default() }
}

async fn fertig(m: &Manager, id: i64) -> PathBuf {
    for _ in 0..3000 {
        m.tick(false);
        let it = m.get(id).unwrap();
        if it.state == State::Done {
            return it.path.into();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{:?}", m.get(id).unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn zu_grosse_warten_und_die_kleine_laedt() {
    let (gross, klein) = (spawn(Config::new(40 * MB)).await, spawn(Config::new(2 * MB)).await);
    let dir = tempfile::tempdir().unwrap();
    let (m, frei) = open(dir.path(), RESERVE + 10 * MB);
    let mut ids = vec![];
    for _ in 0..5 {
        ids.push(m.add(&gross.url("/file"), start()).await.unwrap().id);
    }
    let k = m.add(&klein.url("/file"), start()).await.unwrap().id;
    for _ in 0..5 {
        m.fill_slots().await;
    }
    fertig(&m, k).await;
    let laufwerk = drive(dir.path());
    for id in &ids {
        let it = m.get(*id).unwrap();
        assert_eq!(it.state, State::Queued);
        assert_eq!(it.error.unwrap(), format!("Wartet auf Platz auf {laufwerk} (es fehlen 0.1 GB)"));
    }
    // Solange nichts frei wird, hoert der Server nichts
    let vorher = gross.stats.requests.load(SeqCst);
    for _ in 0..5 {
        m.fill_slots().await;
    }
    assert_eq!(gross.stats.requests.load(SeqCst), vorher);

    // Platz fuer zwei: genau zwei starten, die Vordersten zuerst
    frei.store(RESERVE + 80 * MB, SeqCst);
    m.fill_slots().await;
    let wartet = |id: &i64| m.get(*id).unwrap().error.is_some();
    assert_eq!(ids.iter().map(wartet).collect::<Vec<_>>(), [false, false, true, true, true]);
    frei.store(u64::MAX / 2, SeqCst);
    for id in ids {
        m.fill_slots().await;
        assert_eq!(sha256_file(&fertig(&m, id).await), expected_sha256(40 * MB));
    }
}

/// Fuers Entpacken: Was laufende Downloads noch brauchen, ist schon vergeben.
#[tokio::test(flavor = "multi_thread")]
async fn sagt_wie_viel_platz_fehlt() {
    let dir = tempfile::tempdir().unwrap();
    let (m, _) = open(dir.path(), RESERVE + 100 * MB);
    assert_eq!(m.lacks_space(dir.path(), 100 * MB), None);
    assert_eq!(m.lacks_space(dir.path(), 100 * MB + 1), Some(0.1), "die Reserve bleibt frei");
    assert_eq!(m.lacks_space(dir.path(), 100 * MB + 1_200_000_000), Some(1.2));
    assert!(m.lacks_space(dir.path(), u64::MAX).is_some(), "kein Ueberlauf");

    let mut cfg = Config::new(40 * MB);
    cfg.throttle_bps = Some(1000);
    let srv = spawn(cfg).await;
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    assert_eq!(m.get(it.id).unwrap().state, State::Running);
    assert_eq!(m.lacks_space(dir.path(), 50 * MB), None);
    assert_eq!(m.lacks_space(dir.path(), 90 * MB), Some(0.1));
    m.pause(it.id).await.unwrap();
    m.set_free_space(|_| None);
    assert_eq!(m.lacks_space(dir.path(), u64::MAX), None, "unbekannt");
}

#[tokio::test(flavor = "multi_thread")]
async fn andere_laufwerke_laden_weiter_und_der_umzug_dorthin_hilft() {
    let srv = spawn(Config::new(5 * MB)).await;
    let (voll, leer) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (m, _) = open(voll.path(), 0);
    let weg = leer.path().to_path_buf();
    m.set_free_space(move |p| Some(if p.starts_with(&weg) { u64::MAX / 2 } else { 0 }));
    let a = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    assert!(m.get(a.id).unwrap().error.unwrap().starts_with("Wartet auf Platz auf "));
    let r = m.move_items(&[a.id], leer.path()).await;
    assert_eq!(r[0].error, None);
    let p = fertig(&m, a.id).await;
    assert_eq!(p, leer.path().join("file"));
    assert_eq!(sha256_file(&p), expected_sha256(5 * MB));
}

/// Tut so, als waere die Platte nach `bytes` voll.
fn platte(m: &Manager, bytes: u64) -> Arc<AtomicU64> {
    let passt = Arc::new(AtomicU64::new(bytes));
    let rest = passt.clone();
    m.engine().set_fault(move |s| match s {
        Step::Write(n) => {
            let voll = |_| std::io::Error::from(std::io::ErrorKind::StorageFull);
            rest.fetch_update(SeqCst, SeqCst, |r| r.checked_sub(n as u64)).map(|_| ()).map_err(voll)
        }
        _ => Ok(()),
    });
    passt
}

/// Mittendrin voll: Das Geladene bleibt, und sobald Platz ist, geht es dort weiter.
#[tokio::test(flavor = "multi_thread")]
async fn mittendrin_voll() {
    for ranges in [true, false] {
        let mut cfg = Config::new(20 * MB);
        cfg.ranges = ranges;
        let srv = spawn(cfg).await;
        let dir = tempfile::tempdir().unwrap();
        let (m, frei) = open(dir.path(), u64::MAX / 2);
        let passt = platte(&m, 8 * MB);
        let it = m.add(&srv.url("/file"), start()).await.unwrap();
        m.fill_slots().await;
        frei.store(0, SeqCst);
        for _ in 0..500 {
            m.tick(false);
            if m.get(it.id).unwrap().state != State::Running {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let steht = m.get(it.id).unwrap();
        assert_eq!(steht.state, State::Queued, "{steht:?}");
        assert!(steht.error.unwrap().starts_with("Wartet auf Platz auf "));
        let vorher = srv.stats.requests.load(SeqCst);
        // Anlegen, Start und je Verbindung eine
        assert!(vorher <= 4, "Sofort aufhoeren statt {vorher} Anfragen");
        m.fill_slots().await;
        assert_eq!(srv.stats.requests.load(SeqCst), vorher);

        passt.store(u64::MAX / 2, SeqCst);
        frei.store(u64::MAX / 2, SeqCst);
        m.resume(it.id).await.unwrap();
        assert_eq!(sha256_file(&fertig(&m, it.id).await), expected_sha256(20 * MB));
    }
}

/// Kann der Server nicht fortsetzen, leert der Neustart die alte Teildatei: Ihr Platz zaehlt als frei.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn eigene_alte_teildatei_zaehlt_als_frei() {
    let mut cfg = Config::new(20 * MB);
    cfg.ranges = false;
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let (m, frei) = open(dir.path(), u64::MAX / 2);
    let passt = platte(&m, 8 * MB);
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    m.fill_slots().await;
    for _ in 0..500 {
        m.tick(false);
        if m.get(it.id).unwrap().state != State::Running {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(m.get(it.id).unwrap().state, State::Queued);
    passt.store(u64::MAX / 2, SeqCst);
    frei.store(RESERVE + 10 * MB, SeqCst);
    m.resume(it.id).await.unwrap();
    m.fill_slots().await;
    assert_eq!(m.get(it.id).unwrap().state, State::Queued, "8 + 10 MB reichen nicht fuer 20");
    frei.store(RESERVE + 14 * MB, SeqCst);
    // Nach dem Plattenfehler gilt noch die kurze Wartezeit bis zum naechsten Versuch
    for _ in 0..100 {
        m.fill_slots().await;
        if m.get(it.id).unwrap().state != State::Queued {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(sha256_file(&fertig(&m, it.id).await), expected_sha256(20 * MB));
}
