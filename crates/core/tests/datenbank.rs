//! Kaputte und gesperrte Datenbank: Velo bleibt benutzbar, loescht nichts und sagt Bescheid.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use velo_core::{AddOptions, FileMode, Manager, Settings, State, Trouble};
use velo_engine::Step;
use velo_store::Store;
use velo_testserver::{Config, expected_sha256, sha256_file, spawn};

const MB: u64 = 1 << 20;

fn settings(dir: &Path) -> Settings {
    Settings { auto_parallel: false, ..Settings::new(dir.to_path_buf()) }
}

fn start() -> AddOptions {
    AddOptions { start: true, ..Default::default() }
}

async fn fertig(m: &Manager, id: i64) {
    for _ in 0..3000 {
        m.tick(false);
        if m.get(id).is_ok_and(|i| i.state == State::Done) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{:?}", m.get(id));
}

/// Eintraege und eigene Einstellungen, danach beendet
async fn gefuellt(dir: &Path, n: usize) -> PathBuf {
    let db = dir.join("velo.db");
    let m = Manager::open(&db, settings(dir)).unwrap();
    let own = Settings { interface: Some("Mein VPN".into()), download_dir: dir.join("eigener"), ..settings(dir) };
    m.set_settings(own).await.unwrap();
    for i in 0..n {
        // Mit Termin: wird ohne Netzzugriff angelegt
        let opts = AddOptions { scheduled_at: Some(4_000_000_000), filename: Some(format!("{i}.bin")), ..start() };
        m.add(&format!("http://127.0.0.1:9/{i}"), opts).await.unwrap();
    }
    drop(m);
    // Alles aus dem WAL in die Datei selbst
    Connection::open(&db).unwrap().query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).unwrap();
    db
}

#[tokio::test(flavor = "multi_thread")]
async fn unlesbare_datenbank_wird_beiseitegelegt() {
    for inhalt in [b"keine Datenbank ".repeat(1000), vec![0xA5; 8192]] {
        let srv = spawn(Config::new(MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("velo.db");
        std::fs::write(&db, &inhalt).unwrap();
        let vpn = Settings { interface: Some("Mein VPN".into()), ..settings(dir.path()) };
        let (m, trouble) = Manager::open_or_rescue(&db, vpn.clone()).unwrap();
        let Some(Trouble::Damaged { aside, .. }) = trouble else { panic!("{trouble:?}") };
        assert_eq!(std::fs::read(&aside).unwrap(), inhalt, "unveraendert aufgehoben");
        assert_eq!(m.settings().interface, vpn.interface, "VPN-Vorgabe gilt weiter");
        assert!(m.add(&srv.url("/file"), start()).await.is_err(), "ohne VPN geht nichts hinaus");
        m.set_settings(settings(dir.path())).await.unwrap();
        let it = m.add(&srv.url("/file"), start()).await.unwrap();
        fertig(&m, it.id).await;
        assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(MB));
        drop(m);
        // Beim naechsten Mal ist alles in Ordnung
        let (m, trouble) = Manager::open_or_rescue(&db, vpn).unwrap();
        assert!(trouble.is_none(), "{trouble:?}");
        assert_eq!(m.list().unwrap().len(), 1);
        assert!(aside.exists());
    }
}

/// Die ersten Seiten sind heil, weiter hinten ist die Datei zerstoert: Das faellt beim Oeffnen
/// auf, nicht erst beim Benutzen. Einstellungen und lesbare Eintraege ziehen um.
#[tokio::test(flavor = "multi_thread")]
async fn teilweise_kaputt_behaelt_die_einstellungen() {
    let dir = tempfile::tempdir().unwrap();
    let db = gefuellt(dir.path(), 200).await;
    let mut inhalt = std::fs::read(&db).unwrap();
    let ab = inhalt.len() / 2 / 4096 * 4096;
    inhalt[ab..].fill(0x5A);
    std::fs::write(&db, &inhalt).unwrap();
    let (m, trouble) = Manager::open_or_rescue(&db, settings(dir.path())).unwrap();
    let Some(Trouble::Damaged { aside, kept }) = trouble else { panic!("{trouble:?}") };
    assert_eq!(std::fs::read(aside).unwrap(), inhalt);
    assert_eq!(m.settings().interface.as_deref(), Some("Mein VPN"));
    assert_eq!(m.settings().download_dir, dir.path().join("eigener"));
    let l = m.list().unwrap();
    assert!(l.len() == kept && (20..200).contains(&kept), "{kept} gerettet");
    assert!(l.iter().all(|i| i.filename == format!("{}.bin", i.id - 1) && i.state == State::Queued));
    let rest: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert!(!rest.iter().any(|n| n.to_string_lossy().contains("lesen") || n.to_string_lossy().contains("neu")), "Arbeitskopie liegt noch da: {rest:?}");
}

/// Zerstoert die Wurzelseite einer Tabelle oder eines Index.
fn seite_zerstoeren(db: &Path, name: &str) {
    let c = Connection::open(db).unwrap();
    let page: usize = c.query_row("SELECT rootpage FROM sqlite_master WHERE name = ?1", [name], |r| r.get(0)).unwrap();
    drop(c);
    let mut inhalt = std::fs::read(db).unwrap();
    inhalt[(page - 1) * 4096..page * 4096].fill(0x5A);
    std::fs::write(db, inhalt).unwrap();
}

/// Ist nur ein Index oder die Segmenttabelle hin, bleibt die ganze Liste. Ein Stand, der nicht
/// mehr vollstaendig ist, gilt nicht: Sonst fehlte der Datei am Ende ein Stueck.
#[tokio::test(flavor = "multi_thread")]
async fn eine_kaputte_seite_kostet_nicht_die_liste() {
    for (name, stand_bleibt) in [("segments_dl", true), ("sqlite_autoindex_kv_1", true), ("segments", false)] {
        let dir = tempfile::tempdir().unwrap();
        let db = gefuellt(dir.path(), 5).await;
        let mut st = Store::open(&db).unwrap();
        let info = velo_engine::ProbeInfo { size: Some(1000), ..st.get(2).unwrap().info };
        st.set_info(2, &info).unwrap();
        st.save_checkpoint(2, &[(100, 200), (500, 1000)], 400).unwrap();
        st.set_kv("fertig:x", "1").unwrap();
        drop(st);
        seite_zerstoeren(&db, name);
        let (m, trouble) = Manager::open_or_rescue(&db, settings(dir.path())).unwrap();
        assert!(matches!(trouble, Some(Trouble::Damaged { kept: 5, .. })), "{name}: {trouble:?}");
        assert_eq!(m.settings().interface.as_deref(), Some("Mein VPN"), "{name}");
        let l = m.list().unwrap();
        assert!(l.iter().all(|i| i.scheduled_at == Some(4_000_000_000)), "{name}: {l:?}");
        assert_eq!(m.get(2).unwrap().done, if stand_bleibt { 400 } else { 0 }, "{name}");
        drop(m);
        let st = Store::open(&db).unwrap();
        assert_eq!(st.load_checkpoint(2).unwrap(), stand_bleibt.then(|| vec![(100, 200), (500, 1000)]), "{name}");
        assert_eq!(st.get_kv("fertig:x").unwrap().as_deref(), Some("1"), "{name}");
    }
}

/// Ohne lesbare Einstellungen ist offen, ob ein VPN gewaehlt war: Dann laedt nichts von selbst los.
#[tokio::test(flavor = "multi_thread")]
async fn ohne_einstellungen_startet_gerettetes_nicht_von_selbst() {
    let dir = tempfile::tempdir().unwrap();
    let db = gefuellt(dir.path(), 3).await;
    seite_zerstoeren(&db, "kv");
    let (m, trouble) = Manager::open_or_rescue(&db, settings(dir.path())).unwrap();
    assert!(matches!(trouble, Some(Trouble::Damaged { kept: 3, .. })), "{trouble:?}");
    assert!(m.list().unwrap().iter().all(|i| i.state == State::Paused));
}

/// Laesst sich keine neue Datenbank anlegen (Laufwerk voll), bleibt die alte an ihrem Platz. Sonst
/// begaenne der naechste Start wortlos mit einer leeren Liste.
#[tokio::test(flavor = "multi_thread")]
async fn ohne_neue_datenbank_bleibt_die_kaputte_liegen() {
    let dir = tempfile::tempdir().unwrap();
    let db = gefuellt(dir.path(), 3).await;
    seite_zerstoeren(&db, "segments_dl");
    let inhalt = std::fs::read(&db).unwrap();
    // Ein Ordner unter diesem Namen: Die neue Datei kann nicht entstehen
    let im_weg = dir.path().join("velo.db.neu");
    std::fs::create_dir(&im_weg).unwrap();
    let (m, trouble) = Manager::open_or_rescue(&db, settings(dir.path())).unwrap();
    assert!(matches!(trouble, Some(Trouble::Unavailable { .. })), "{trouble:?}");
    assert_eq!(std::fs::read(&db).unwrap(), inhalt, "nichts angeruehrt");
    drop(m);
    std::fs::remove_dir(&im_weg).unwrap();
    let (m, trouble) = Manager::open_or_rescue(&db, settings(dir.path())).unwrap();
    assert!(matches!(trouble, Some(Trouble::Damaged { kept: 3, .. })), "{trouble:?}");
    assert_eq!(m.list().unwrap().len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn gesperrte_datenbank_bleibt_liegen_und_velo_laeuft() {
    let dir = tempfile::tempdir().unwrap();
    let db = gefuellt(dir.path(), 3).await;
    let other = Connection::open(&db).unwrap();
    other.execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; UPDATE downloads SET error = 'x'").unwrap();
    let (m, trouble) = Manager::open_or_rescue(&db, settings(dir.path())).unwrap();
    assert!(matches!(trouble, Some(Trouble::Unavailable { .. })), "{trouble:?}");
    assert_eq!(m.settings().interface.as_deref(), Some("Mein VPN"), "Bindung gilt auch jetzt");
    assert!(m.list().unwrap().is_empty());
    drop(m);
    other.execute_batch("ROLLBACK").unwrap();
    drop(other);
    let (m, trouble) = Manager::open_or_rescue(&db, settings(dir.path())).unwrap();
    assert!(trouble.is_none(), "{trouble:?}");
    assert_eq!(m.list().unwrap().len(), 3);
}

/// Ein anderes Programm (Sicherung, Virenscanner) sperrt die Datenbank, waehrend ein Download fertig
/// wird: Der Eintrag darf danach nicht ewig als "laeuft" dastehen.
#[tokio::test(flavor = "multi_thread")]
async fn ende_waehrend_einer_sperre_geht_nicht_verloren() {
    let srv = spawn(Config { throttle_bps: Some(MB), ..Config::new(2 * MB) }).await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velo.db");
    let m = Manager::open(&db, Settings { connections: 2, ..settings(dir.path()) }).unwrap();
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    while m.get(it.id).unwrap().state != State::Running {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let other = Connection::open(&db).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    while std::fs::metadata(&it.path).map_or(0, |f| f.len()) < 2 * MB {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // Meldet das Ende, scheitert beim Speichern aber an der Sperre
    while !m.tick(false).iter().any(|t| t.state == State::Done) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(m.get(it.id).unwrap().state, State::Running, "Sperre war zu kurz");
    other.execute_batch("ROLLBACK").unwrap();
    fertig(&m, it.id).await;
    assert_eq!(m.get(it.id).unwrap().done, 2 * MB);
}

async fn bis_laeuft(m: &Manager, id: i64) {
    while !m.tick(false).iter().any(|t| t.id == id && t.done > 0) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Solange sich ein Ende nicht speichern laesst, bleibt Velo bedienbar: Anzeige und VPN-Pruefung
/// stehen nicht, und andere Downloads halten trotzdem an.
#[tokio::test(flavor = "multi_thread")]
async fn sperre_haelt_weder_anzeige_noch_pause_auf() {
    let srv = spawn(Config { throttle_bps: Some(MB), ..Config::new(MB) }).await;
    let lang = spawn(Config { throttle_bps: Some(MB), ..Config::new(200 * MB) }).await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velo.db");
    let m = Manager::open(&db, Settings { connections: 1, max_parallel: 2, ..settings(dir.path()) }).unwrap();
    let b = m.add(&lang.url("/file"), start()).await.unwrap().id;
    bis_laeuft(&m, b).await;
    let a = m.add(&srv.url("/file"), start()).await.unwrap().id;
    bis_laeuft(&m, a).await;
    let c = m.add(&lang.url("/file?c"), start()).await.unwrap().id;
    let other = Connection::open(&db).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let (mut ended, mut slowest) = (None::<Instant>, Duration::ZERO);
    while ended.is_none_or(|t| t.elapsed() < Duration::from_millis(2500)) {
        let t = Instant::now();
        if m.tick(false).iter().any(|t| t.id == a && t.state == State::Done) {
            ended = Some(Instant::now());
        }
        slowest = slowest.max(t.elapsed());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(slowest < Duration::from_secs(2), "Anzeige stand {slowest:?}");
    assert!(m.pause_all().await.is_err(), "laesst sich noch nicht speichern");
    assert!(m.tick(false).is_empty(), "laedt ungebremst weiter");
    other.execute_batch("ROLLBACK").unwrap();
    fertig(&m, a).await;
    assert_eq!([b, c].map(|id| m.get(id).unwrap().state), [State::Paused; 2]);
    assert!(m.get(b).unwrap().done > 0);
}

/// Ein Ende, das noch nicht gespeichert ist, zaehlt beim Entfernen: Die fertige Datei bleibt, und
/// ein neuer Eintrag mit derselben Nummer erbt nichts.
#[tokio::test(flavor = "multi_thread")]
async fn entfernen_kennt_das_ungespeicherte_ende() {
    let srv = spawn(Config { throttle_bps: Some(2 * MB), ..Config::new(MB) }).await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velo.db");
    let m = Manager::open(&db, settings(dir.path())).unwrap();
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    bis_laeuft(&m, it.id).await;
    let other = Connection::open(&db).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    while !m.tick(false).iter().any(|t| t.state == State::Done) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    other.execute_batch("ROLLBACK").unwrap();
    assert_eq!(m.get(it.id).unwrap().state, State::Running, "Ende ist noch nicht gespeichert");
    m.clear(true, true).await.unwrap();
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(MB));
    let opts = AddOptions { filename: Some("neu.bin".into()), ..Default::default() };
    let neu = m.add(&srv.url("/file?neu"), opts).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    m.tick(false);
    assert_eq!((neu.id, m.get(neu.id).unwrap().state), (it.id, State::Paused));
}

/// USB-Stick abgezogen: Dass sich der Stand nicht sichern laesst, ist beim Entfernen egal.
#[tokio::test(flavor = "multi_thread")]
async fn entfernen_geht_auch_wenn_das_sichern_scheitert() {
    let srv = spawn(Config { throttle_bps: Some(MB), ..Config::new(50 * MB) }).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path())).unwrap();
    m.engine().set_fault(|s| if s == Step::Sync { Err(std::io::ErrorKind::NotConnected.into()) } else { Ok(()) });
    for how in 0..3 {
        let id = m.add(&srv.url("/file"), start()).await.unwrap().id;
        m.add(&srv.url("/file?2"), AddOptions::default()).await.unwrap();
        bis_laeuft(&m, id).await;
        match how {
            0 => m.remove(id, true).await.unwrap(),
            1 => assert_eq!(m.remove_items(&[id], FileMode::Delete).await.unwrap().removed, [id]),
            _ => {}
        }
        m.clear(true, true).await.unwrap();
        assert!(m.list().unwrap().is_empty(), "{how}");
    }
}

/// Ein einzelner unlesbarer Eintrag darf nicht die ganze Liste mitnehmen.
#[tokio::test(flavor = "multi_thread")]
async fn ein_kaputter_eintrag_verdirbt_nicht_die_liste() {
    let dir = tempfile::tempdir().unwrap();
    let db = gefuellt(dir.path(), 3).await;
    Connection::open(&db).unwrap().execute("UPDATE downloads SET info = '{kaputt', headers = '[' WHERE id = 2", []).unwrap();
    let m = Manager::open(&db, settings(dir.path())).unwrap();
    let l = m.list().unwrap();
    assert_eq!(l.len(), 3);
    assert_eq!(l.iter().find(|i| i.id == 2).unwrap().filename, "1.bin");
    m.remove(2, true).await.unwrap();
    assert_eq!(m.list().unwrap().len(), 2);
}

/// Unlesbare Einstellungen duerfen nie still die Bindung ans VPN loesen.
#[tokio::test(flavor = "multi_thread")]
async fn kaputte_einstellungen_behalten_die_vpn_bindung() {
    let dir = tempfile::tempdir().unwrap();
    let db = gefuellt(dir.path(), 0).await;
    let c = Connection::open(&db).unwrap();
    c.execute("UPDATE kv SET value = json_set(value, '$.max_parallel', 'vier') WHERE key = 'settings'", []).unwrap();
    drop(c);
    let m = Manager::open(&db, settings(dir.path())).unwrap();
    assert_eq!(m.settings().interface.as_deref(), Some("Mein VPN"));
    assert_eq!(m.settings().max_parallel, 4, "nur das Unlesbare faellt auf die Vorgabe");
    m.set_resolver(|_| None::<IpAddr>);
    assert!(m.net_guard().is_err());
}
