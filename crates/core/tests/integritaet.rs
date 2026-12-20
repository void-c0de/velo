//! Dateiwechsel auf dem Server, Zugangsdaten nach dem Laden, Server mit falschen Groessen.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use velo_core::{AddOptions, Added, Item, Manager, Settings};
use velo_store::{State, Store};
use velo_testserver::{Config, TestServer, expected_sha256, expected_sha256_of, sha256_file, spawn};

const MB: u64 = 1 << 20;

fn open(dir: &Path) -> Manager {
    let s = Settings { auto_parallel: false, ..Settings::new(dir.to_path_buf()) };
    Manager::open(&dir.join("velo.db"), s).unwrap()
}

fn start() -> AddOptions {
    AddOptions { start: true, ..Default::default() }
}

fn mit(cookie: &str) -> AddOptions {
    let headers = [("Cookie", cookie), ("Referer", "https://example.org/konto")];
    AddOptions { headers: headers.map(|(k, v)| (k.to_string(), v.to_string())).to_vec(), ..start() }
}

fn teil(path: &str) -> PathBuf {
    velo_engine::part_path(Path::new(path))
}

fn gesendet(srv: &TestServer) -> u64 {
    srv.stats.bytes_sent.load(Ordering::SeqCst)
}

async fn warte(m: &Manager, id: i64, pred: impl Fn(State, u64) -> bool) -> Item {
    for _ in 0..3000 {
        let live = m.tick(false).into_iter().any(|t| t.id == id && pred(t.state, t.done));
        let it = m.get(id).unwrap();
        if live || pred(it.state, it.done) {
            return it;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("Download {id} steht bei {:?}", m.get(id).unwrap());
}

/// Startet `id` noch einmal und wartet auf das Ende, egal welches.
async fn nochmal(m: &Manager, id: i64) -> Item {
    m.resume(id).await.unwrap();
    warte(m, id, |s, _| matches!(s, State::Done | State::Failed)).await;
    m.get(id).unwrap()
}

/// Gedrosselter Server, dazu ein Download, der nach einem Teil pausiert ist
async fn angefangen(cfg: Config) -> (TestServer, tempfile::TempDir, Manager, Item) {
    let size = cfg.size;
    let srv = spawn(Config { throttle_bps: Some(2 * MB), ..cfg }).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let id = m.add(&srv.url("/file"), start()).await.unwrap().id;
    warte(&m, id, |_, done| done > size / 3).await;
    m.pause(id).await.unwrap();
    let it = m.get(id).unwrap();
    assert!(it.state == State::Paused && it.done < size);
    (srv, dir, m, it)
}

// ---- Dateiwechsel beim Start ----

#[tokio::test(flavor = "multi_thread")]
async fn andere_groesse_haelt_an_und_behaelt_das_geladene() {
    let size = 8 * MB;
    let (srv, _dir, m, it) = angefangen(Config::new(size)).await;
    let neu = Config { etag: "\"v2\"".into(), version: 3, ..Config::new(size + MB) };
    srv.set(neu.clone());
    for _ in 0..2 {
        let row = nochmal(&m, it.id).await;
        let text = row.error.unwrap_or_default();
        assert_eq!((row.state, row.done, row.size), (State::Failed, it.done, Some(size)), "{text}");
        assert!(text.contains("andere Datei") && text.contains(&(size + MB).to_string()), "{text}");
        assert_eq!(std::fs::metadata(teil(&it.path)).unwrap().len(), size);
    }
    // Der Hoster hatte sich nur vertan: weiter, wo es aufgehoert hat
    srv.set(Config::new(size));
    let before = gesendet(&srv);
    let row = nochmal(&m, it.id).await;
    assert_eq!((row.state, row.error), (State::Done, None));
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size));
    assert!(gesendet(&srv) - before < size - it.done / 2, "von vorn geladen");

    // „Neu laden“ nimmt die neue Datei
    let (srv, _dir, m, it) = angefangen(Config::new(size)).await;
    srv.set(neu);
    assert_eq!(nochmal(&m, it.id).await.state, State::Failed);
    m.redownload_items(&[it.id]).await.unwrap();
    warte(&m, it.id, |s, _| s == State::Done).await;
    let row = m.get(it.id).unwrap();
    assert_eq!((row.size, row.done, row.error), (Some(size + MB), size + MB, None));
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256_of(size + MB, 3));
}

#[tokio::test(flavor = "multi_thread")]
async fn anderer_archivteil_wird_nie_unter_altem_namen_geladen() {
    let size = 6 * MB;
    let teil_nr = |n: &str| Config { filename: Some(format!("Film.part{n}.rar")), ..Config::new(size) };
    let (srv, _dir, m, it) = angefangen(teil_nr("61")).await;
    srv.set(teil_nr("60"));
    let row = nochmal(&m, it.id).await;
    let text = row.error.unwrap_or_default();
    assert_eq!((row.state, row.done), (State::Failed, it.done), "{text}");
    assert!(text.contains("Film.part60.rar") && text.contains("Film.part61.rar"), "{text}");
    // Auch „Von vorn laden“ darf Teil 60 nicht als Teil 61 speichern und kostet nichts
    m.redownload_items(&[it.id]).await.unwrap();
    warte(&m, it.id, |s, _| s == State::Failed).await;
    assert_eq!(m.get(it.id).unwrap().done, it.done, "Geladenes verloren");
    assert_eq!(std::fs::metadata(&it.path).unwrap().len(), 0);
    // Der Hoster hatte sich nur vertan: weiter, wo es aufgehoert hat
    srv.set(teil_nr("61"));
    let before = gesendet(&srv);
    assert_eq!(nochmal(&m, it.id).await.state, State::Done);
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size));
    assert!(gesendet(&srv) - before < size - it.done / 2, "von vorn geladen");

    // Noch nichts geladen, aber schon der falsche Teil
    srv.set(teil_nr("07"));
    let neu = m.add(&srv.url("/file"), AddOptions::default()).await.unwrap();
    srv.set(teil_nr("8"));
    assert_eq!(nochmal(&m, neu.id).await.state, State::Failed);
    // Andere Schreibweise oder gar keine Nummer ist kein anderer Teil
    for name in ["film.part008.rar", "download.bin"] {
        let neu = m.add(&srv.url("/file"), AddOptions::default()).await.unwrap();
        assert!(neu.filename.contains("part8"), "{}", neu.filename);
        srv.set(Config { filename: Some(name.into()), ..Config::new(size) });
        assert_eq!(nochmal(&m, neu.id).await.state, State::Done, "{name}");
        srv.set(teil_nr("8"));
    }
}

/// „Von vorn laden“ verwirft das Geladene erst, wenn der Server die Datei wirklich liefert.
#[tokio::test(flavor = "multi_thread")]
async fn von_vorn_laden_verwirft_erst_wenn_der_server_liefert() {
    let size = 8 * MB;
    let (srv, _dir, m, it) = angefangen(Config::new(size)).await;
    let gesperrt = Config { require_cookie: Some("sid=x".into()), ..Config::new(size) };
    srv.set(gesperrt);
    assert_eq!(nochmal(&m, it.id).await.state, State::Failed);
    m.redownload_items(&[it.id]).await.unwrap();
    warte(&m, it.id, |s, _| s == State::Failed).await;
    let row = m.get(it.id).unwrap();
    assert!(row.error.unwrap().contains("403"));
    assert_eq!(row.done, it.done, "Geladenes verloren");
    // „Erneut versuchen“ macht weiter
    srv.set(Config::new(size));
    let before = gesendet(&srv);
    assert_eq!(nochmal(&m, it.id).await.state, State::Done);
    assert!(gesendet(&srv) - before < size - it.done / 2, "von vorn geladen");

    // Liefert er, geht es wirklich von vorn los, aber nur dieses eine Mal
    let (srv, _dir, m, it) = angefangen(Config::new(size)).await;
    srv.set(Config { ranges: false, require_cookie: Some("sid=x".into()), ..Config::new(size) });
    assert_eq!(nochmal(&m, it.id).await.state, State::Failed);
    srv.set(Config { throttle_bps: Some(2 * MB), ..Config::new(size) });
    let before = gesendet(&srv);
    m.redownload_items(&[it.id]).await.unwrap();
    warte(&m, it.id, |s, _| s == State::Running).await;
    warte(&m, it.id, |_, done| done > size / 3).await;
    m.pause(it.id).await.unwrap();
    let neu = m.get(it.id).unwrap();
    assert!(gesendet(&srv) - before >= neu.done, "nicht von vorn geladen");
    srv.set(Config::new(size));
    let before = gesendet(&srv);
    assert_eq!(nochmal(&m, it.id).await.state, State::Done);
    assert!(gesendet(&srv) - before < size - neu.done / 2, "noch einmal von vorn geladen");
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size));
}

/// „Ersetzen“ im Browser gilt auch, wenn dort erst ein Teil der alten Datei liegt.
#[tokio::test(flavor = "multi_thread")]
async fn ersetzen_gilt_auch_fuer_angefangenes() {
    let size = 8 * MB;
    let neu = Config { etag: "\"v2\"".into(), version: 3, ..Config::new(size + MB) };
    for (was, adresse, stand) in [
        ("pausiert", "/file?v=2", State::Paused),
        ("gleiche Adresse", "/file", State::Paused),
        ("gescheitert", "/file", State::Failed),
        ("laeuft", "/file?v=2", State::Running),
    ] {
        let (srv, dir, m, it) = angefangen(Config::new(size)).await;
        if stand == State::Running {
            srv.set(Config { throttle_bps: Some(MB / 4), ..Config::new(size) });
            m.resume(it.id).await.unwrap();
            warte(&m, it.id, |s, _| s == State::Running).await;
        }
        srv.set(neu.clone());
        if stand == State::Failed {
            assert_eq!(nochmal(&m, it.id).await.state, State::Failed);
        }
        assert_eq!(m.get(it.id).unwrap().state, stand, "{was}");
        let opts = || AddOptions {
            dir: Some(dir.path().into()),
            filename: Some(it.filename.clone()),
            replace: true,
            ..start()
        };
        let (same, how) = m.add_or_reuse(&srv.url(adresse), opts()).await.unwrap();
        assert_eq!((same.id, how), (it.id, Added::New), "{was}");
        warte(&m, it.id, |s, _| matches!(s, State::Done | State::Failed)).await;
        let row = m.get(it.id).unwrap();
        assert_eq!((row.state, row.error, row.size), (State::Done, None, Some(size + MB)), "{was}");
        assert!(row.url.ends_with(adresse), "{was}: {}", row.url);
        assert_eq!(sha256_file(Path::new(&it.path)), neu.sha256(), "{was}");
        assert_eq!(m.list().unwrap().len(), 1, "{was}: zweiter Eintrag");
    }

    // Dieselbe Datei noch einmal angeklickt: weiter, nicht von vorn
    let (srv, dir, m, it) = angefangen(Config::new(size)).await;
    srv.set(Config::new(size));
    let before = gesendet(&srv);
    let opts = AddOptions { dir: Some(dir.path().into()), filename: Some(it.filename.clone()), replace: true, ..start() };
    let (same, how) = m.add_or_reuse(&srv.url("/file?v=1"), opts).await.unwrap();
    assert_eq!((same.id, how), (it.id, Added::Resumed));
    warte(&m, it.id, |s, _| s == State::Done).await;
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size));
    assert!(gesendet(&srv) - before < size - it.done / 2, "von vorn geladen");
}

/// Gleiche Groesse, nur ein paar andere Bytes, aber neuer ETag und neues Datum: neue Fassung.
#[tokio::test(flavor = "multi_thread")]
async fn korrigierte_fassung_beginnt_von_vorn() {
    let size = 6 * MB;
    let (srv, _dir, m, it) = angefangen(Config::new(size)).await;
    let neu = Config {
        etag: "\"v2\"".into(),
        last_modified: "Thu, 17 Dec 2026 10:00:00 GMT".into(),
        patches: (0..12).map(|i| (i * MB / 2 + 99_000, i * MB / 2 + 99_008)).collect(),
        ..Config::new(size)
    };
    srv.set(neu.clone());
    assert_eq!(nochmal(&m, it.id).await.state, State::Done);
    assert_eq!(sha256_file(Path::new(&it.path)), neu.sha256(), "zwei Fassungen gemischt");
}

/// Server ohne ETag und Datum: gleiche Groesse, anderer Inhalt. Nie mischen, sondern neu.
#[tokio::test(flavor = "multi_thread")]
async fn andere_fassung_ohne_kennung_beginnt_von_vorn() {
    let size = 6 * MB;
    let namenlos = |version| Config { etag: String::new(), last_modified: String::new(), version, ..Config::new(size) };
    let (srv, _dir, m, it) = angefangen(namenlos(0)).await;
    srv.set(namenlos(5));
    assert_eq!(nochmal(&m, it.id).await.state, State::Done);
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256_of(size, 5));

    // unveraendert: nur der Rest
    let (srv, _dir, m, it) = angefangen(namenlos(0)).await;
    let before = gesendet(&srv);
    assert_eq!(nochmal(&m, it.id).await.state, State::Done);
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size));
    assert!(gesendet(&srv) - before < size - it.done / 2, "von vorn geladen");
}

/// Beim naechsten Mal antwortet ein anderer Knoten: kein Grund, von vorn zu beginnen.
#[tokio::test(flavor = "multi_thread")]
async fn anderer_cdn_knoten_verwirft_den_stand_nicht() {
    let size = 6 * MB;
    let alt = Config::new(size);
    let b = |datum: &str| ("\"b\"".to_string(), datum.to_string());
    for (was, nodes) in [
        // Antwortet nur noch `b` mit anderem ETag und anderem Datum, gilt die Datei als neu
        ("gleiches Datum", vec![b(&alt.last_modified)]),
        ("anderes Datum, der alte antwortet auch noch", vec![b("Thu, 17 Dec 2026 10:00:00 GMT"), (alt.etag.clone(), alt.last_modified.clone())]),
    ] {
        let (srv, _dir, m, it) = angefangen(alt.clone()).await;
        // Gedrosselt, sonst zaehlt mit, was der Server auf abgelehnte Antworten noch vorausschickt
        srv.set(Config { nodes, throttle_bps: Some(4 * MB), ..alt.clone() });
        let before = gesendet(&srv);
        assert_eq!(nochmal(&m, it.id).await.state, State::Done, "{was}");
        assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size), "{was}");
        assert!(gesendet(&srv) - before < size - it.done / 2, "{was}: von vorn geladen");
    }
}

// ---- Falsche Groessen ----

/// Der Server schickt mehr als angekuendigt. Auch beim zweiten Versuch gilt das nie als fertig.
#[tokio::test(flavor = "multi_thread")]
async fn mehr_als_angekuendigt_wird_nie_fertig() {
    let size = 2 * MB;
    for surplus in [MB as i64, -7] {
        let srv = spawn(Config { ranges: false, surplus, ..Config::new(size) }).await;
        let dir = tempfile::tempdir().unwrap();
        let m = open(dir.path());
        let id = m.add(&srv.url("/file"), AddOptions::default()).await.unwrap().id;
        for _ in 0..2 {
            let row = nochmal(&m, id).await;
            assert_eq!(row.state, State::Failed, "{surplus}");
            assert!(row.error.unwrap().contains("angekündigt"));
            assert_eq!(std::fs::metadata(&row.path).unwrap().len(), 0, "{surplus}");
        }
    }
}

// ---- Cookies ----

fn kopfzeilen(dir: &Path, id: i64) -> Vec<(String, String)> {
    Store::open(&dir.join("velo.db")).unwrap().get(id).unwrap().headers
}

#[tokio::test(flavor = "multi_thread")]
async fn cookies_verschwinden_nach_dem_laden() {
    let size = 4 * MB;
    let cfg = |cookie: &str| Config { require_cookie: Some(cookie.into()), ..Config::new(size) };
    let srv = spawn(Config { throttle_bps: Some(2 * MB), ..cfg("sid=geheim") }).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let (it, how) = m.add_or_reuse(&srv.url("/file"), mit("sid=geheim")).await.unwrap();
    assert_eq!(how, Added::New);
    warte(&m, it.id, |_, done| done > size / 4).await;
    m.pause(it.id).await.unwrap();
    assert_eq!(kopfzeilen(dir.path(), it.id).len(), 2, "zum Fortsetzen noch noetig");
    assert_eq!(nochmal(&m, it.id).await.state, State::Done);
    assert_eq!(kopfzeilen(dir.path(), it.id), []);

    // Noch einmal angeklickt: Velo fragt nach. Bis zur Antwort steht nichts in der Datenbank.
    srv.set(Config { version: 2, ..cfg("sid=frisch") });
    let (same, how) = m.add_or_reuse(&srv.url("/file"), mit("sid=frisch")).await.unwrap();
    assert_eq!((same.id, how), (it.id, Added::Already));
    assert_eq!(kopfzeilen(dir.path(), it.id), []);
    m.redownload_items(&[it.id]).await.unwrap();
    warte(&m, it.id, |s, _| s == State::Done).await;
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256_of(size, 2));
    assert_eq!(kopfzeilen(dir.path(), it.id), []);

    // „Ersetzen“ im Browser geht denselben Weg
    srv.set(cfg("sid=ersetzen"));
    let target = Path::new(&it.path);
    let opts = AddOptions {
        dir: target.parent().map(Into::into),
        filename: Some("file".into()),
        replace: true,
        ..mit("sid=ersetzen")
    };
    let (same, _) = m.add_or_reuse(&srv.url("/file"), opts).await.unwrap();
    assert_eq!(same.id, it.id);
    warte(&m, it.id, |s, _| s == State::Done).await;
    assert_eq!(sha256_file(target), expected_sha256(size));

    // Aus der Liste entfernt und wieder angeklickt: neuer Eintrag, gleich fertig
    m.clear(false, false).await.unwrap();
    let (done, how) = m.add_or_reuse(&srv.url("/file"), mit("sid=ersetzen")).await.unwrap();
    assert_eq!((done.state, how), (State::Done, Added::Already));
    assert_eq!(kopfzeilen(dir.path(), done.id), []);
    srv.set(Config { version: 4, ..cfg("sid=ersetzen") });
    m.redownload_items(&[done.id]).await.unwrap();
    warte(&m, done.id, |s, _| s == State::Done).await;
    assert_eq!(sha256_file(target), expected_sha256_of(size, 4));

    // Ohne Anmeldung lehnt der Server ab: Meldung statt Datenverlust
    m.redownload_items(&[done.id]).await.unwrap();
    let row = warte(&m, done.id, |s, _| s == State::Failed).await;
    assert!(m.get(row.id).unwrap().error.unwrap().contains("403"));
    assert_eq!(sha256_file(target), expected_sha256_of(size, 4), "alte Datei verloren");

    // Auch in den Dateien der Datenbank bleibt nichts zurueck
    drop(m);
    for name in ["velo.db", "velo.db-wal"] {
        let raw = std::fs::read(dir.path().join(name)).unwrap_or_default();
        assert!(!raw.windows(4).any(|w| w == b"sid="), "Cookie steht noch in {name}");
    }
}
