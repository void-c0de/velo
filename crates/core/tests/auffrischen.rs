//! Abgelaufene Links: frischen holen und an derselben Stelle weiterladen.

use std::path::Path;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use velo_core::{AddOptions, Added, Item, Manager, Settings};
use velo_store::State;
use velo_testserver::{Config, Fault, TestServer, expected_sha256, expected_sha256_of, sha256_file, spawn};

const MB: u64 = 1 << 20;
const SIZE: u64 = 8 * MB;
/// Unterwegs Verlorenes, weit weniger als noch einmal von vorn
const SLACK: u64 = 2 * MB;

fn open(dir: &Path) -> Manager {
    let s = Settings { auto_parallel: false, ..Settings::new(dir.to_path_buf()) };
    Manager::open(&dir.join("velo.db"), s).unwrap()
}

fn start() -> AddOptions {
    AddOptions { start: true, ..Default::default() }
}

/// Jeder Link gilt nur fuer so viele Bytes
fn befristet(link_bytes: u64) -> Config {
    Config { link_bytes: Some(link_bytes), throttle_bps: Some(2 * MB), ..Config::new(SIZE) }
}

fn gesendet(srv: &TestServer) -> u64 {
    srv.stats.bytes_sent.load(SeqCst)
}

async fn bis(was: impl Fn() -> bool) {
    for _ in 0..6000 {
        if was() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("dauert zu lange");
}

/// Wartet, bis der Eintrag zur Ruhe kommt. Zwischendurch darf er nie weniger haben als zuvor.
async fn ende(m: &Manager, id: i64) -> Item {
    for _ in 0..6000 {
        m.tick(false);
        m.fill_slots().await;
        let it = m.get(id).unwrap();
        if matches!(it.state, State::Done | State::Failed | State::Paused) {
            // Der letzte Stand wird nebenher gesichert
            tokio::time::sleep(Duration::from_millis(200)).await;
            return m.get(id).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("steht bei {:?}", m.get(id).unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn hoster_link_laeuft_ab_und_velo_laedt_nur_den_rest() {
    for expired in [403, 410, 200] {
        let srv = spawn(Config { expired, ..befristet(SIZE * 5 / 8) }).await;
        let dir = tempfile::tempdir().unwrap();
        let m = open(dir.path());
        let id = m.add(&srv.url("/hoster"), start()).await.unwrap().id;
        let it = ende(&m, id).await;
        assert_eq!((it.state, it.error), (State::Done, None), "{expired}");
        assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(SIZE), "{expired}");
        assert!(gesendet(&srv) < SIZE + SLACK, "{expired}: von vorn geladen, {} Bytes", gesendet(&srv));
        assert_eq!(srv.stats.pages.load(SeqCst), 2, "{expired}: einmal neu aufgeloest");
    }
}

/// Direktlink, dessen erster Link nach gut der Haelfte ablaeuft
async fn abgelaufen(merken: impl Fn(&Manager, i64)) -> (TestServer, tempfile::TempDir, Manager, Item) {
    let srv = spawn(befristet(SIZE * 5 / 8)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let id = m.add(&srv.url("/file?link=1"), start()).await.unwrap().id;
    merken(&m, id);
    let it = ende(&m, id).await;
    assert_eq!(it.state, State::Paused, "{it:?}");
    // Auf einem ausgelasteten PC dauert das Sichern des letzten Standes laenger
    bis(|| m.get(id).unwrap().done > SIZE / 3).await;
    let it = m.get(id).unwrap();
    assert!(it.done < SIZE, "{it:?}");
    (srv, dir, m, it)
}

fn vom_browser(m: &Manager, id: i64) {
    m.set_page(id, "https://hoster.example/datei").unwrap();
}

fn vom_klick(m: &Manager, id: i64) {
    m.set_click_page(id, "https://forum.example/liste").unwrap();
}

fn neue_fassung() -> Config {
    Config { version: 3, etag: "\"v2\"".into(), last_modified: "Thu, 17 Dec 2026 10:00:00 GMT".into(), ..befristet(MB) }
}

fn namenlos(version: u8) -> Config {
    Config { version, etag: String::new(), last_modified: String::new(), ..Config::new(SIZE) }
}

#[tokio::test(flavor = "multi_thread")]
async fn frischer_link_aus_dem_browser_liefert_nur_den_rest() {
    let (srv, _dir, m, it) = abgelaufen(vom_browser).await;
    assert!(it.error.unwrap().contains("wartet auf einen frischen"));
    assert_eq!(m.take_stale(), [(it.id, false)]);
    assert_eq!(m.take_stale(), [], "nur einmal gefragt");

    m.refresh_from(it.id, &srv.url("/file?link=2"), &[]).await.unwrap();
    let row = ende(&m, it.id).await;
    assert_eq!((row.state, row.error), (State::Done, None));
    assert_eq!(sha256_file(Path::new(&row.path)), expected_sha256(SIZE));
    assert!(gesendet(&srv) < SIZE + SLACK, "von vorn geladen");

    // „Neu laden“ mit frischem Link faengt dagegen bei 0 an
    let (srv, _dir, m, it) = abgelaufen(vom_browser).await;
    srv.set(Config::new(SIZE));
    let before = gesendet(&srv);
    m.redownload_from(it.id, &srv.url("/file?link=2"), &[]).await.unwrap();
    assert_eq!(ende(&m, it.id).await.state, State::Done);
    assert!(gesendet(&srv) - before >= SIZE);
}

#[tokio::test(flavor = "multi_thread")]
async fn andere_datei_gleicher_groesse_wird_nie_gemischt() {
    for falsch in [neue_fassung(), Config { throttle_bps: None, ..namenlos(5) }] {
        let (srv, _dir, m, it) = abgelaufen(vom_browser).await;
        m.take_stale();
        srv.set(Config { link_bytes: Some(4 * MB), ..falsch });
        let e = m.refresh_from(it.id, &srv.url("/file?link=2"), &[]).await.unwrap_err();
        assert!(e.to_string().contains("passt nicht sicher"), "{e}");
        let row = m.get(it.id).unwrap();
        assert_eq!((row.state, row.done, row.url), (State::Failed, it.done, it.url), "Stand oder Adresse verloren");
        assert_eq!(row.error, Some(e.to_string()));

        // Noch einmal: wieder ueber den Browser, und der richtige Link macht weiter
        m.resume(it.id).await.unwrap();
        let row = ende(&m, it.id).await;
        assert_eq!((row.state, row.done), (State::Paused, it.done));
        assert_eq!(m.take_stale(), [(it.id, false)]);
        srv.set(Config::new(SIZE));
        m.refresh_from(it.id, &srv.url("/file?link=3"), &[]).await.unwrap();
        assert_eq!(ende(&m, it.id).await.state, State::Done);
        assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(SIZE));
    }
}

/// Auch wenn Velo die Hoster-Seite selbst neu aufloest.
#[tokio::test(flavor = "multi_thread")]
async fn andere_datei_hinter_der_hoster_seite_haelt_an() {
    let srv = spawn(befristet(SIZE * 5 / 8)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let id = m.add(&srv.url("/hoster"), start()).await.unwrap().id;
    bis(|| m.tick(false).iter().any(|t| t.done >= SIZE / 3)).await;
    // Der alte Link gilt damit als abgelaufen, der naechste liefert die neue Datei
    srv.set(Config { link_bytes: Some(2 * MB), ..neue_fassung() });
    let row = ende(&m, id).await;
    assert_eq!(row.state, State::Failed, "{row:?}");
    assert!(row.error.as_ref().unwrap().contains("passt nicht sicher"), "{row:?}");
    bis(|| m.get(id).unwrap().done >= SIZE / 3).await;
    assert!(std::fs::metadata(velo_engine::part_path(Path::new(&row.path))).is_ok());
    // „Neu laden“ nimmt die neue Datei
    srv.set(Config { link_bytes: None, throttle_bps: None, ..neue_fassung() });
    m.redownload_items(&[id]).await.unwrap();
    assert_eq!(ende(&m, id).await.state, State::Done);
    assert_eq!(sha256_file(Path::new(&row.path)), expected_sha256_of(SIZE, 3));
}

#[tokio::test(flavor = "multi_thread")]
async fn keine_endlosschleife_wenn_frische_links_nichts_bringen() {
    let tot = || Config { probe_only: true, ..Config::new(SIZE) };
    let srv = spawn(tot()).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let id = m.add(&srv.url("/hoster"), start()).await.unwrap().id;
    let row = ende(&m, id).await;
    assert_eq!((row.state, row.error.as_deref()), (State::Failed, Some("Server antwortet mit Status 403")));
    assert_eq!(srv.stats.pages.load(SeqCst), 2);
    for _ in 0..20 {
        m.tick(false);
        m.fill_slots().await;
    }
    assert_eq!((m.get(id).unwrap().state, srv.stats.pages.load(SeqCst)), (State::Failed, 2));

    // Ueber den Browser genauso
    let (srv, _dir, m, it) = abgelaufen(vom_browser).await;
    m.take_stale();
    srv.set(tot());
    m.refresh_from(it.id, &srv.url("/file?link=2"), &[]).await.unwrap();
    let row = ende(&m, it.id).await;
    assert_eq!((row.state, row.done), (State::Failed, it.done), "{row:?}");
    assert_eq!(m.take_stale(), []);
    // Der Nutzer versucht es selbst noch einmal: wieder genau eine Nachfrage
    m.resume(it.id).await.unwrap();
    assert_eq!(ende(&m, it.id).await.state, State::Paused);
    assert_eq!(m.take_stale(), [(it.id, false)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn selbst_angeklickter_download_wartet_auf_den_naechsten_klick() {
    let (srv, _dir, m, it) = abgelaufen(vom_klick).await;
    assert!(it.error.unwrap().contains("klickst du den Download noch einmal an"));
    assert_eq!(m.take_stale(), [], "Velo klickt dort nie selbst");
    let seiten = m.to_click().unwrap();
    assert_eq!(seiten.iter().map(|(i, p)| (i.id, p.as_str())).collect::<Vec<_>>(), [(it.id, "https://forum.example/liste")]);

    // Andere Dateien derselben Seite
    let fremd = |c: Config| async move {
        let srv = spawn(c).await;
        (srv.url("/file?link=9"), srv)
    };
    let gross = fremd(Config::new(SIZE + 1)).await;
    let inhalt = fremd(namenlos(7)).await;
    for (url, _srv) in [&gross, &inhalt] {
        assert!(m.refresh_any(&[it.id], url, &[], Some("file")).await.unwrap().is_none(), "{url}");
        let row = m.get(it.id).unwrap();
        assert_eq!((row.state, row.done, &row.url), (State::Paused, it.done, &it.url));
    }

    let same = m.refresh_any(&[it.id], &srv.url("/file?link=2"), &[], Some("anders.bin")).await.unwrap();
    assert_eq!(same.unwrap().id, it.id);
    assert_eq!(ende(&m, it.id).await.state, State::Done);
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(SIZE));
    assert!(gesendet(&srv) < SIZE + SLACK, "von vorn geladen");
}

/// Gleicher Name und gleiche Groesse, aber anderer Inhalt: ein eigener Download, der alte wartet weiter.
#[tokio::test(flavor = "multi_thread")]
async fn andere_datei_mit_gleichem_namen_wird_ein_neuer_download() {
    let (srv, _dir, m, it) = abgelaufen(vom_klick).await;
    let andere = spawn(namenlos(7)).await;
    let (neu, how) = m.add_or_reuse(&andere.url("/file?link=9"), start()).await.unwrap();
    assert_eq!(how, Added::New);
    assert_eq!(ende(&m, neu.id).await.state, State::Done);
    assert_eq!(sha256_file(Path::new(&neu.path)), expected_sha256_of(SIZE, 7));
    let row = m.get(it.id).unwrap();
    assert_eq!((row.state, row.done, &row.url, &row.error), (State::Paused, it.done, &it.url, &it.error));

    m.remove(neu.id, true).await.unwrap();
    // Dieselbe Datei setzt dagegen fort
    let (same, how) = m.add_or_reuse(&srv.url("/file?link=2"), start()).await.unwrap();
    assert_eq!((same.id, how), (it.id, Added::Resumed));
    assert_eq!(ende(&m, it.id).await.state, State::Done);
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(SIZE));
}

/// Nach einem Neustart geht fuer das, was von selbst weiterlaeuft, kein Tab auf.
#[tokio::test(flavor = "multi_thread")]
async fn nach_dem_neustart_fragt_velo_erst_nach() {
    let srv = spawn(befristet(SIZE)).await;
    let dir = tempfile::tempdir().unwrap();
    let id = {
        let m = open(dir.path());
        let id = m.add(&srv.url("/file?link=1"), start()).await.unwrap().id;
        vom_browser(&m, id);
        bis(|| m.tick(false).iter().any(|t| t.done >= SIZE / 3)).await;
        m.checkpoint_all().await;
        id
    };
    srv.set(befristet(1));
    let m = open(dir.path());
    let it = ende(&m, id).await;
    assert!(it.state == State::Paused && it.done > 0, "{it:?}");
    assert_eq!(m.take_stale(), [(id, true)]);

    // Kommt nichts mehr aus dem Browser, sagt der Eintrag, wie es weitergeht
    assert!(!m.browser_works_on(&[id]).unwrap());
    assert_eq!(m.get(id).unwrap().error, it.error);
    assert!(m.browser_works_on(&[]).unwrap());
    assert!(m.get(id).unwrap().error.unwrap().contains("Fortsetzen"));
    assert!(m.browser_works_on(&[id]).unwrap(), "wieder angestellt");
    assert_eq!(m.get(id).unwrap().error, it.error);

    m.resume(id).await.unwrap();
    assert_eq!(ende(&m, id).await.state, State::Paused);
    assert_eq!(m.take_stale(), [(id, false)]);
}

/// Auch ohne Daten: Unter dem Namen des Eintrags darf keine fremde Datei landen.
#[tokio::test(flavor = "multi_thread")]
async fn andere_datei_auch_ohne_geladenes_abgelehnt() {
    let srv = spawn(Config::new(MB)).await;
    let andere = spawn(Config::new(MB + 1)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file?link=1"), AddOptions::default()).await.unwrap();
    vom_browser(&m, it.id);
    let e = m.refresh_from(it.id, &andere.url("/file?link=2"), &[]).await.unwrap_err();
    assert!(e.is_other_file(), "{e}");
    assert_eq!(m.get(it.id).unwrap().url, it.url);
}

/// Der frische Link wartet auf einen Platz und laeuft dabei ab: Das war kein Versuch.
#[tokio::test(flavor = "multi_thread")]
async fn in_der_warteschlange_abgelaufener_link_wird_noch_einmal_geholt() {
    let (srv, _dir, m, it) = abgelaufen(vom_browser).await;
    m.set_settings(Settings { max_parallel: 1, ..m.settings() }).await.unwrap();
    let voll = spawn(Config { throttle_bps: Some(50_000), ..Config::new(20 * MB) }).await;
    let b = m.add(&voll.url("/file"), start()).await.unwrap().id;
    bis(|| m.get(b).unwrap().state == State::Running).await;
    let mut geholt = 0;
    loop {
        assert_eq!(m.take_stale(), [(it.id, false)]);
        geholt += 1;
        assert!(geholt < 10, "Endlosschleife");
        srv.set(Config::new(SIZE));
        let row = m.refresh_from(it.id, &srv.url(&format!("/file?link=n{geholt}")), &[]).await.unwrap();
        assert_eq!(row.state, State::Queued);
        srv.set(befristet(0));
        m.pause(b).await.unwrap();
        let row = ende(&m, it.id).await;
        assert_eq!(row.done, it.done);
        if row.state == State::Failed {
            break;
        }
        m.resume(b).await.unwrap();
        bis(|| m.get(b).unwrap().state == State::Running).await;
    }
    assert!(geholt > 1, "schon der erste zaehlte");
}

/// Die Meldung verspricht, dass das Geladene bleibt. Das gilt auch nach einem Neustart.
#[tokio::test(flavor = "multi_thread")]
async fn unpassender_link_verwirft_auch_nach_neustart_nichts() {
    let (srv, dir, m, it) = abgelaufen(vom_browser).await;
    srv.set(neue_fassung());
    m.refresh_from(it.id, &srv.url("/file?link=2"), &[]).await.unwrap_err();
    drop(m);
    srv.set(Config { link_bytes: None, ..neue_fassung() });
    for geplant in [false, true] {
        let m = open(dir.path());
        if geplant {
            m.schedule(it.id, Some(unix() + 1)).await.unwrap();
        } else {
            m.resume(it.id).await.unwrap();
        }
        let row = ende(&m, it.id).await;
        assert_eq!((row.state, row.done), (State::Failed, it.done), "{geplant}: {row:?}");
        assert!(row.error.unwrap().contains("passt nicht sicher"));
    }
}

fn unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

/// Wer pausiert, will Ruhe: kein neuer Tab, und der frische Link startet nichts.
#[tokio::test(flavor = "multi_thread")]
async fn pause_gilt_auch_beim_warten_auf_den_browser() {
    let (srv, _dir, m, it) = abgelaufen(vom_browser).await;
    m.pause_all().await.unwrap();
    assert_eq!(m.take_stale(), [], "Vermerk von vorher");
    assert_eq!(m.get(it.id).unwrap().error, None);

    // Der Tab war schon offen
    srv.set(Config::new(SIZE));
    let url = srv.url("/file?link=2");
    m.refresh_from(it.id, &url, &[]).await.unwrap();
    m.fill_slots().await;
    let row = m.get(it.id).unwrap();
    assert_eq!((row.state, row.done, &row.url), (State::Paused, it.done, &url));

    let vorher = gesendet(&srv);
    m.resume(it.id).await.unwrap();
    assert_eq!(ende(&m, it.id).await.state, State::Done);
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(SIZE));
    assert!(gesendet(&srv) - vorher < SIZE, "von vorn geladen");
}

/// „Neu laden“ faengt bei 0 an, auch wenn dafuer erst ein frischer Link kommen muss.
#[tokio::test(flavor = "multi_thread")]
async fn neu_laden_mit_abgelaufenem_link_beginnt_von_vorn() {
    for klick in [true, false] {
        let (srv, _dir, m, it) = abgelaufen(if klick { vom_klick } else { vom_browser }).await;
        m.take_stale();
        m.redownload_items(&[it.id]).await.unwrap();
        let row = ende(&m, it.id).await;
        assert_eq!((row.state, row.done), (State::Paused, it.done), "bis dahin bleibt der Stand: {row:?}");

        srv.set(Config { link_bytes: None, throttle_bps: None, ..neue_fassung() });
        let vorher = gesendet(&srv);
        let url = srv.url("/file?link=2");
        if klick {
            m.refresh_any(&[it.id], &url, &[], None).await.unwrap().unwrap();
        } else {
            m.refresh_from(it.id, &url, &[]).await.unwrap();
        }
        let row = ende(&m, it.id).await;
        assert_eq!((row.state, row.error), (State::Done, None), "{klick}");
        assert!(gesendet(&srv) - vorher >= SIZE, "{klick}: nur der Rest");
        assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256_of(SIZE, 3));
    }
}

fn abgelehnt(retry_after: Option<&str>) -> Config {
    Config { faults: vec![Fault::Status(503)], retry_after: retry_after.map(Into::into), ..Config::new(SIZE) }
}

/// Der Server ist gerade ausgelastet, wenn der frische Link kommt: Der bleibt und wird spaeter benutzt.
#[tokio::test(flavor = "multi_thread")]
async fn frischer_link_wartet_auf_einen_ausgelasteten_server() {
    let (srv, _dir, m, it) = abgelaufen(vom_browser).await;
    m.take_stale();
    srv.set(abgelehnt(Some("3600")));
    let url = srv.url("/file?link=2");
    let row = m.refresh_from(it.id, &url, &[]).await.unwrap();
    assert_eq!((row.state, &row.url, row.done), (State::Queued, &url, it.done));
    assert!(row.error.as_ref().unwrap().contains("ausgelastet"), "{row:?}");
    assert!(row.retry_at.unwrap() > unix() + 3500, "{row:?}");

    srv.set(Config::new(SIZE));
    let vorher = gesendet(&srv);
    m.resume(it.id).await.unwrap();
    assert_eq!(ende(&m, it.id).await.state, State::Done);
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(SIZE));
    assert!(gesendet(&srv) - vorher < SIZE, "von vorn geladen");
}

/// Auch ohne Verbindung geht der frische Link nicht verloren.
#[tokio::test(flavor = "multi_thread")]
async fn frischer_link_wartet_auf_die_verbindung() {
    let (_srv, _dir, m, it) = abgelaufen(vom_browser).await;
    let weg = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let url = format!("http://{weg}/file?link=2");
    let row = m.refresh_from(it.id, &url, &[]).await.unwrap();
    assert_eq!((row.state, &row.url, row.done), (State::Queued, &url, it.done));
    assert!(row.error.unwrap().contains("Keine Verbindung"));
    m.pause_all().await.unwrap();
}

/// Ungeprueft uebernommen und dann doch die falsche Datei: anhalten, Stand und alte Adresse bleiben.
#[tokio::test(flavor = "multi_thread")]
async fn spaet_geprueft_und_unpassend_behaelt_adresse_und_stand() {
    for falsch in [neue_fassung(), Config::new(SIZE + 1)] {
        let (srv, _dir, m, it) = abgelaufen(vom_browser).await;
        srv.set(abgelehnt(None));
        m.refresh_from(it.id, &srv.url("/file?link=2"), &[]).await.unwrap();
        srv.set(Config { link_bytes: None, ..falsch });
        m.resume(it.id).await.unwrap();
        let row = ende(&m, it.id).await;
        assert_eq!((row.state, row.done, &row.url), (State::Failed, it.done, &it.url), "{row:?}");
    }
    // Auch ohne Geladenes
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file?link=1"), AddOptions::default()).await.unwrap();
    vom_browser(&m, it.id);
    srv.set(abgelehnt(None));
    m.schedule(it.id, None).await.unwrap();
    m.refresh_from(it.id, &srv.url("/file?link=2"), &[]).await.unwrap();
    srv.set(Config::new(MB + 1));
    m.resume(it.id).await.unwrap();
    let row = ende(&m, it.id).await;
    assert_eq!((row.state, &row.url), (State::Failed, &it.url), "{row:?}");
}

/// Laeuft der frische Link ab, waehrend der Server ausgelastet ist, war das noch kein Versuch.
#[tokio::test(flavor = "multi_thread")]
async fn beim_warten_auf_den_server_abgelaufener_link_wird_noch_einmal_geholt() {
    let (srv, _dir, m, it) = abgelaufen(vom_browser).await;
    let mut geholt = 0;
    loop {
        assert_eq!(m.take_stale(), [(it.id, false)]);
        geholt += 1;
        assert!(geholt < 10, "Endlosschleife");
        // Die Pruefung klappt, erst der Start wird abgelehnt
        srv.set(Config { faults: vec![Fault::None, Fault::Status(503)], retry_after: Some("1".into()), ..Config::new(SIZE) });
        if srv.stats.requests.load(SeqCst) % 2 == 1 {
            srv.stats.requests.fetch_add(1, SeqCst);
        }
        m.refresh_from(it.id, &srv.url(&format!("/file?link=n{geholt}")), &[]).await.unwrap();
        bis(|| m.get(it.id).unwrap().error.is_some()).await;
        let row = m.get(it.id).unwrap();
        assert!(row.state == State::Queued && row.error.as_ref().unwrap().contains("ausgelastet"), "{row:?}");
        srv.set(befristet(0));
        let row = ende(&m, it.id).await;
        assert_eq!(row.done, it.done);
        if row.state == State::Failed {
            break;
        }
    }
    assert!(geholt > 1, "schon der erste zaehlte");
}

/// Ungeprueft uebernommen, dann Neustart: Die Pruefung holt Velo trotzdem nach.
#[tokio::test(flavor = "multi_thread")]
async fn ungepruefter_link_bleibt_auch_nach_neustart_ungeprueft() {
    for falsch in [neue_fassung(), Config::new(SIZE + 1)] {
        let (srv, dir, m, it) = abgelaufen(vom_browser).await;
        srv.set(abgelehnt(Some("3600")));
        m.refresh_from(it.id, &srv.url("/file?link=2"), &[("Cookie".into(), "a=1".into())]).await.unwrap();
        drop(m);
        srv.set(Config { link_bytes: None, ..falsch });
        let m = open(dir.path());
        m.resume(it.id).await.unwrap();
        let row = ende(&m, it.id).await;
        assert_eq!((row.state, row.done, &row.url), (State::Failed, it.done, &it.url), "{row:?}");
    }
    // Auch ohne Geladenes
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file?link=1"), AddOptions::default()).await.unwrap();
    vom_browser(&m, it.id);
    srv.set(abgelehnt(None));
    m.refresh_from(it.id, &srv.url("/file?link=2"), &[]).await.unwrap();
    drop(m);
    srv.set(Config::new(MB + 1));
    let m = open(dir.path());
    m.resume(it.id).await.unwrap();
    let row = ende(&m, it.id).await;
    assert_eq!((row.state, &row.url), (State::Failed, &it.url), "{row:?}");

    // Der richtige Link hinterlaesst keinen Vermerk, und ein entfernter Eintrag auch nicht
    let vermerke = || {
        let st = velo_store::Store::open(&dir.path().join("velo.db")).unwrap();
        st.kv_prefix("frisch:").unwrap().len()
    };
    for entfernen in [false, true] {
        srv.set(abgelehnt(None));
        m.refresh_from(it.id, &srv.url("/file?link=3"), &[]).await.unwrap();
        m.pause(it.id).await.unwrap();
        m.refresh_from(it.id, &srv.url("/file?link=4"), &[]).await.unwrap();
        assert_eq!(vermerke(), 1);
        srv.set(Config::new(MB));
        if entfernen {
            m.remove(it.id, true).await.unwrap();
        } else {
            m.resume(it.id).await.unwrap();
            assert_eq!(ende(&m, it.id).await.state, State::Done);
        }
        assert_eq!(vermerke(), 0, "{entfernen}");
        if !entfernen {
            srv.set(abgelehnt(None));
            m.redownload_items(&[it.id]).await.unwrap();
        }
    }
}

/// Der angehaltene Eintrag `file`, und ein anderer Download belegt den einzigen Platz des Servers.
async fn abgelaufen_und_belegt() -> (TestServer, tempfile::TempDir, Manager, Item, i64) {
    let (srv, dir, m, it) = abgelaufen(vom_klick).await;
    srv.set(Config { max_conns: Some(1), throttle_bps: Some(MB / 4), ..Config::new(SIZE) });
    let opts = AddOptions { filename: Some("a.bin".into()), connections: Some(1), ..start() };
    let a = m.add(&srv.url("/file?a"), opts).await.unwrap().id;
    bis(|| m.get(a).unwrap().state == State::Running && srv.stats.active.load(SeqCst) == 1).await;
    (srv, dir, m, it, a)
}

/// Der Nutzer klickt noch einmal, waehrend Velo den Server selbst belegt: Der alte Eintrag wartet
/// mit dem frischen Link und laedt danach nur den Rest.
#[tokio::test(flavor = "multi_thread")]
async fn klick_bei_selbst_belegtem_server_setzt_den_alten_eintrag_fort() {
    let (srv, _dir, m, it, a) = abgelaufen_und_belegt().await;
    let url = srv.url("/file?link=2");
    assert!(m.refresh_any(&[it.id], &url, &[], Some("anders.bin")).await.is_err(), "ohne Groesse zaehlt nur der Name");
    assert_eq!(m.get(it.id).unwrap().url, it.url);

    let row = m.refresh_any(&[it.id], &url, &[], Some("file")).await.unwrap().expect("zugeordnet");
    assert_eq!((row.id, row.state, row.done, &row.url), (it.id, State::Queued, it.done, &url));
    assert!(row.error.unwrap().contains("ausgelastet"));
    m.pause(a).await.unwrap();
    srv.set(Config::new(SIZE));
    let vorher = gesendet(&srv);
    assert_eq!(ende(&m, it.id).await.state, State::Done);
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(SIZE));
    assert!(gesendet(&srv) - vorher < SIZE, "von vorn geladen");
}

/// Zugeordnet war nur nach dem Namen. War es doch eine andere Datei, wartet der alte Eintrag
/// weiter auf seinen Klick, und der Download wird ein eigener.
#[tokio::test(flavor = "multi_thread")]
async fn falsch_zugeordneter_klick_wird_doch_ein_eigener_download() {
    for neustart in [false, true] {
        let (srv, dir, mut m, it, a) = abgelaufen_und_belegt().await;
        let url = srv.url("/file?link=2");
        m.refresh_any(&[it.id], &url, &[], Some("file")).await.unwrap().expect("zugeordnet");
        // Zuerst: Sobald der Platz frei ist, geht es los
        srv.set(Config { link_bytes: None, throttle_bps: None, ..neue_fassung() });
        if neustart {
            m.pause_all().await.unwrap();
        } else {
            m.pause(a).await.unwrap();
        }
        if neustart {
            drop(m);
            m = open(dir.path());
            m.resume(it.id).await.unwrap();
        }
        let row = ende(&m, it.id).await;
        assert_eq!((row.state, row.done, &row.url, &row.error), (State::Paused, it.done, &it.url, &it.error), "{neustart}");
        assert_eq!(m.to_click().unwrap().len(), 1);
        bis(|| m.list().unwrap().len() == 3).await;
        let neu = m.list().unwrap().into_iter().find(|i| i.url == url).unwrap();
        assert_eq!(ende(&m, neu.id).await.state, State::Done);
        assert_eq!(sha256_file(Path::new(&neu.path)), expected_sha256_of(SIZE, 3));
    }
}

/// Zwei Dateien mit gleichem Namen, beide vor der Pruefung angeklickt: Die zweite verdraengt die
/// erste nicht, sonst waere die nirgends mehr.
#[tokio::test(flavor = "multi_thread")]
async fn zweiter_klick_verdraengt_den_ungeprueften_ersten_nicht() {
    let (srv, _dir, m, it, _a) = abgelaufen_und_belegt().await;
    let (eins, zwei) = (srv.url("/file?link=2"), srv.url("/file?link=3"));
    m.refresh_any(&[it.id], &eins, &[], Some("file")).await.unwrap().expect("zugeordnet");
    assert!(m.refresh_any(&[it.id], &zwei, &[], Some("file")).await.is_err(), "wird ein eigener Download");
    assert_eq!(m.get(it.id).unwrap().url, eins);
    // Derselbe Klick noch einmal gehoert weiter dazu
    assert_eq!(m.refresh_any(&[it.id], &eins, &[], Some("file")).await.unwrap().unwrap().id, it.id);
}

/// Viele Seiten nutzen fuer alle Dateien dieselbe Adresse, und Chromium nennt keinen Namen. Ist
/// auch die Groesse unbekannt, waere jede Datei recht: Dann wird bei vollem Server nichts zugeordnet.
#[tokio::test(flavor = "multi_thread")]
async fn eintrag_ohne_bekannte_groesse_schluckt_keine_andere_datei() {
    let dir = tempfile::tempdir().unwrap();
    let srv = spawn(Config { max_conns: Some(1), throttle_bps: Some(MB / 4), ..Config::new(SIZE) }).await;
    let m = open(dir.path());
    let opts = AddOptions { filename: Some("a.bin".into()), connections: Some(1), ..start() };
    let a = m.add(&srv.url("/file?a"), opts).await.unwrap().id;
    bis(|| m.get(a).unwrap().state == State::Running && srv.stats.active.load(SeqCst) == 1).await;
    let eins = m.add(&srv.url("/file?id=1"), start()).await.unwrap();
    assert_eq!((eins.state, eins.size), (State::Queued, None));
    let zwei = srv.url("/file?id=2");
    assert!(m.refresh_any(&[eins.id], &zwei, &[], None).await.is_err());
    assert_eq!(m.get(eins.id).unwrap().url, eins.url);
    // Nennt der Browser den Namen, zaehlt der
    assert!(m.refresh_any(&[eins.id], &zwei, &[], Some("file")).await.unwrap().is_some());
}

/// Die angeklickte Datei geht auch dann nicht verloren, wenn der Server gleich nach der Pruefung
/// wieder ablehnt: Der Browser hat sie da laengst an Velo abgegeben.
#[tokio::test(flavor = "multi_thread")]
async fn falsch_zugeordneter_klick_bleibt_auch_bei_ausgelastetem_server() {
    let (srv, _dir, m, it, a) = abgelaufen_und_belegt().await;
    let url = srv.url("/file?link=2");
    m.refresh_any(&[it.id], &url, &[], Some("file")).await.unwrap().expect("zugeordnet");
    // Nur die naechste Anfrage kommt durch, sie nennt eine andere Groesse
    let andere = Config { link_bytes: None, throttle_bps: None, max_conns: None, ..Config::new(SIZE + 1) };
    let mut faults = vec![Fault::Status(429); 1000];
    faults[srv.stats.requests.load(SeqCst) % 1000] = Fault::None;
    srv.set(Config { faults, ..andere.clone() });
    m.pause(a).await.unwrap();
    assert_eq!(ende(&m, it.id).await.state, State::Paused);
    bis(|| m.list().unwrap().iter().any(|i| i.url == url && i.error.is_some())).await;
    let neu = m.list().unwrap().into_iter().find(|i| i.url == url).unwrap();
    assert_eq!(neu.state, State::Queued, "{neu:?}");
    srv.set(andere);
    m.resume(neu.id).await.unwrap();
    assert_eq!(ende(&m, neu.id).await.state, State::Done);
}

/// Ein unfertiger Eintrag derselben Datei ist keine fertige Datei: Der neue Klick laedt trotzdem.
#[tokio::test(flavor = "multi_thread")]
async fn unfertiger_alter_eintrag_haelt_den_neuen_klick_nicht_an() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let named = |n: &str, start| AddOptions { start, filename: Some(n.into()), connections: Some(1), ..Default::default() };
    let alt = m.add(&srv.url("/file?link=1"), named("x.zip", false)).await.unwrap();
    srv.set(Config { max_conns: Some(1), throttle_bps: Some(MB / 4), ..Config::new(SIZE) });
    let a = m.add(&srv.url("/file?a"), named("a.bin", true)).await.unwrap().id;
    bis(|| m.get(a).unwrap().state == State::Running && srv.stats.active.load(SeqCst) == 1).await;
    let (neu, _) = m.add_or_reuse(&srv.url("/file?link=2"), named("x.zip", true)).await.unwrap();
    assert_ne!(neu.id, alt.id);
    srv.set(Config::new(MB));
    m.pause(a).await.unwrap();
    let row = ende(&m, neu.id).await;
    assert_eq!((row.state, row.error), (State::Done, None));
}
