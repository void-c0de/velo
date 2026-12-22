//! Server ausgelastet (429, 503 und Verwandte): warten statt scheitern.

use super::*;
use std::sync::atomic::Ordering;
use velo_testserver::{Config, Fault, Page, TestServer, expected_sha256, sha256_file, spawn, spawn_pages};

const TEXT: &str = "Der Server ist gerade ausgelastet. Velo versucht es von selbst weiter.";
const SIZE: u64 = 64 * 1024;

fn open(dir: &Path) -> Manager {
    let s = Settings { max_parallel: 1, connections: 1, auto_parallel: false, ..Settings::new(dir.join("dl")) };
    Manager::open(&dir.join("velo.db"), s).unwrap()
}

fn refuses(status: u16, retry_after: Option<&str>) -> Config {
    Config { faults: vec![Fault::Status(status)], retry_after: retry_after.map(Into::into), ..Config::new(SIZE) }
}

fn asked(srv: &TestServer) -> usize {
    srv.stats.requests.load(Ordering::SeqCst)
}

async fn until(m: &Manager, id: i64, pred: impl Fn(&Item) -> bool) -> Item {
    let t = Instant::now();
    loop {
        m.tick(false);
        let it = m.get(id).unwrap();
        if pred(&it) {
            return it;
        }
        assert!(t.elapsed() < Duration::from_secs(40), "{it:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Eintrag, dessen Start der Server mit `cfg` beantwortet hat
async fn refused(m: &Manager, srv: &TestServer, cfg: Config) -> Item {
    srv.set(Config::new(SIZE));
    let it = m.add(&srv.url("/file"), AddOptions::default()).await.unwrap();
    srv.set(cfg);
    m.resume(it.id).await.unwrap();
    m.fill_slots().await;
    m.get(it.id).unwrap()
}

/// So viele Sekunden wartet der Eintrag noch, mit Spielraum fuers Runden
fn waits(it: &Item, seconds: i64) -> bool {
    let left = it.retry_at.unwrap_or(0) - unix_seconds();
    (seconds - 5..=seconds + 1).contains(&left)
}

#[tokio::test(flavor = "multi_thread")]
async fn genannte_wartezeit_gilt_auch_nach_neustart_und_belegt_keinen_platz() {
    let (srv, other) = (spawn(Config::new(SIZE)).await, spawn(Config::new(SIZE)).await);
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = refused(&m, &srv, refuses(503, Some("3600"))).await;
    assert_eq!((it.state, it.error.as_deref()), (State::Queued, Some(TEXT)));
    assert!(waits(&it, 3600), "{it:?}");
    drop(m);

    let m = open(dir.path());
    let again = m.get(it.id).unwrap();
    assert_eq!((again.state, again.retry_at, again.error.as_deref()), (State::Queued, it.retry_at, Some(TEXT)));
    let before = asked(&srv);
    let next = m.add(&other.url("/file"), AddOptions { start: true, ..Default::default() }).await.unwrap();
    until(&m, next.id, |i| i.state == State::Done).await;
    m.fill_slots().await;
    assert_eq!(asked(&srv), before, "zu frueh gefragt");

    // Von Hand geht es sofort weiter
    srv.set(Config::new(SIZE));
    m.resume(it.id).await.unwrap();
    let done = until(&m, it.id, |i| i.state == State::Done).await;
    assert_eq!((done.retry_at, done.error), (None, None));
    assert_eq!(sha256_file(Path::new(&done.path)), expected_sha256(SIZE));
}

#[tokio::test(flavor = "multi_thread")]
async fn wartezeit_als_datum_und_hoechstens_ein_tag() {
    let srv = spawn(Config::new(SIZE)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    for (header, seconds) in [("99999999999", 86_400), ("Fri, 31 Dec 2100 23:59:59 GMT", 86_400), ("Unsinn", 30), ("0", 0)] {
        let it = refused(&m, &srv, refuses(429, Some(header))).await;
        assert_eq!(it.state, State::Queued, "{header}: {it:?}");
        assert!(waits(&it, seconds), "{header}: {it:?}");
        m.remove(it.id, true).await.unwrap();
        assert!(m.list().unwrap().is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ohne_angabe_waechst_der_abstand_bis_velo_aufgibt() {
    let srv = spawn(Config::new(SIZE)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    for status in [429, 503, 500, 502, 504, 408] {
        let mut it = refused(&m, &srv, refuses(status, None)).await;
        let mut waited = Vec::new();
        while it.state == State::Queued {
            assert_eq!(it.error.as_deref(), Some(TEXT), "{status}");
            waited.push(it.retry_at.unwrap() - unix_seconds());
            assert!(waited.len() < 100, "{status}: gibt nie auf");
            m.fill_slots_with_clock(|| unix_seconds() + 100_000).await;
            it = m.get(it.id).unwrap();
        }
        assert!((25..=31).contains(&waited[0]) && (55..=61).contains(&waited[1]), "{status}: {waited:?}");
        assert!((1795..=1801).contains(waited.last().unwrap()), "{status}: {waited:?}");
        assert_eq!(waited.len(), 20, "{status}");
        assert_eq!((it.state, it.retry_at), (State::Failed, None));
        assert_eq!(it.error.as_deref(), Some("Der Server war bei jedem Versuch ausgelastet. Versuche es später noch einmal."));
        // „Erneut versuchen“ zaehlt wieder von vorn
        m.resume(it.id).await.unwrap();
        m.fill_slots().await;
        assert!(waits(&m.get(it.id).unwrap(), 30), "{status}");
        m.remove(it.id, true).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn abgelehnte_links_bleiben_fehler() {
    let srv = spawn(Config::new(SIZE)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    for status in [401, 403, 404, 410] {
        let it = refused(&m, &srv, refuses(status, Some("60"))).await;
        assert_eq!((it.state, it.retry_at), (State::Failed, None), "{status}: {it:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pausiert_und_fortgesetzt_startet_sofort() {
    let srv = spawn(Config::new(SIZE)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = refused(&m, &srv, refuses(429, Some("3600"))).await;
    m.pause(it.id).await.unwrap();
    let paused = m.get(it.id).unwrap();
    assert_eq!((paused.state, paused.error, paused.retry_at), (State::Paused, None, None));
    srv.set(Config::new(SIZE));
    m.resume(it.id).await.unwrap();
    until(&m, it.id, |i| i.state == State::Done).await;
}

/// Eine vom Hoster verlangte Wartezeit laesst sich dagegen nicht ueberspringen.
#[tokio::test(flavor = "multi_thread")]
async fn frist_des_hosters_gilt_auch_beim_fortsetzen() {
    let srv = spawn(Config::new(SIZE)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let at = unix_seconds() + 600;
    let it = m.add(&srv.url("/file"), AddOptions { start: true, scheduled_at: Some(at), ..Default::default() }).await.unwrap();
    m.inner.store.lock().unwrap().defer(it.id, at).unwrap();
    m.schedule(it.id, None).await.unwrap();
    m.resume(it.id).await.unwrap();
    m.fill_slots().await;
    assert_eq!(m.get(it.id).unwrap().retry_at, Some(at));
    assert_eq!(asked(&srv), 0);
}

/// Mitten im Laden: Das Geladene bleibt, und die Versuche zaehlen von vorn.
#[tokio::test(flavor = "multi_thread")]
async fn unterwegs_ausgelastet_behaelt_das_geladene() {
    let size = 2 << 20;
    let slow = Config { throttle_bps: Some(512 * 1024), ..Config::new(size) };
    let srv = spawn(slow.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file"), AddOptions::default()).await.unwrap();
    m.inner.retries.lock().unwrap().insert(it.id, Retry { at: Instant::now(), tries: 0, busy: 15 });
    // Nach 300 KB reisst die Antwort ab, danach lehnt der Server jede weitere ab
    srv.set(Config { faults: vec![Fault::Drop(300 * 1024)], ..slow });
    m.inner.store.lock().unwrap().set_state(it.id, State::Queued, None).unwrap();
    m.fill_slots().await;
    // Erst ablehnen, wenn der Server die erste Antwort wirklich schon liefert
    let t = Instant::now();
    while srv.stats.starts.lock().unwrap().is_empty() {
        assert!(t.elapsed() < Duration::from_secs(40), "es wird nichts geladen");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    srv.set(Config { faults: vec![Fault::Status(503)], retry_after: Some("3600".into()), ..Config::new(size) });
    let row = until(&m, it.id, |i| i.state != State::Running).await;
    assert_eq!((row.state, row.error.as_deref()), (State::Queued, Some(TEXT)));
    assert!(waits(&row, 3600), "{row:?}");
    assert_eq!(m.inner.retries.lock().unwrap()[&it.id].busy, 1, "neue Daten setzen den Zaehler zurueck");
    let row = until(&m, it.id, |i| i.done > 0).await;
    assert!(row.done >= 200 * 1024, "{row:?}");

    srv.set(Config::new(size));
    let before = srv.stats.starts.lock().unwrap().len();
    m.resume(it.id).await.unwrap();
    let done = until(&m, it.id, |i| i.state == State::Done).await;
    assert!(srv.stats.starts.lock().unwrap()[before..].iter().all(|s| *s > 0), "von vorn geladen");
    assert_eq!(sha256_file(Path::new(&done.path)), expected_sha256(size));
}

/// Seiten bekannter Hoster ohne Zeitangabe: derselbe Weg, nicht „Keine Verbindung“.
#[tokio::test(flavor = "multi_thread")]
async fn ausgelasteter_hoster_ohne_zeitangabe_wartet() {
    let srv = spawn_pages(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    m.override_hoster("https://pixeldrain.com", &srv.url(""));
    let at = unix_seconds() + 600;
    for status in [429, 502, 503] {
        srv.set(vec![Page::json("/api/file/voll/info", "{}").status(status)]);
        let url = "https://pixeldrain.com/u/voll";
        let it = m.add(url, AddOptions { start: true, scheduled_at: Some(at), ..Default::default() }).await.unwrap();
        m.schedule(it.id, None).await.unwrap();
        m.fill_slots().await;
        let row = m.get(it.id).unwrap();
        assert_eq!((row.state, row.error.as_deref()), (State::Queued, Some(TEXT)), "{status}");
        assert!(waits(&row, 30), "{status}: {row:?}");
        m.remove(it.id, true).await.unwrap();
    }
}

/// Die Absage kommt als ganze Webseite: Sie zaehlt trotzdem, und Velo oeffnet dafuer keinen Browser.
#[tokio::test(flavor = "multi_thread")]
async fn absage_als_webseite_wartet_auch() {
    let srv = spawn_pages(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let at = unix_seconds() + 600;
    let body = "<html><body><h1>Service Unavailable</h1><p>Please try again later.</p></body></html>";
    for (status, named, seconds) in [(503, None, 30), (503, Some("600"), 600), (429, None, 30), (429, Some("600"), 600), (502, None, 30)] {
        let page = Page::html("/datei", body).status(status);
        srv.set(vec![match named {
            Some(s) => page.header("retry-after", s),
            None => page,
        }]);
        let it = m.add(&srv.url("/datei"), AddOptions { start: true, scheduled_at: Some(at), ..Default::default() }).await.unwrap();
        m.schedule(it.id, None).await.unwrap();
        m.fill_slots().await;
        let row = m.get(it.id).unwrap();
        assert_eq!((row.state, row.error.as_deref()), (State::Queued, Some(TEXT)), "{status} {named:?}");
        assert!(waits(&row, seconds), "{status} {named:?}: {row:?}");
        m.remove(it.id, true).await.unwrap();
    }
}

/// Der Starttermin des Nutzers ersetzt die Wartezeit eines ausgelasteten Servers.
#[tokio::test(flavor = "multi_thread")]
async fn starttermin_geht_vor_wartezeit() {
    let srv = spawn(Config::new(SIZE)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = refused(&m, &srv, refuses(429, Some("86400"))).await;
    let at = unix_seconds() + 600;
    // Einen Termin zu loeschen, den es nicht gibt, aendert nichts
    m.schedule(it.id, None).await.unwrap();
    let row = m.get(it.id).unwrap();
    assert_eq!((row.retry_at, row.error.as_deref()), (it.retry_at, Some(TEXT)));
    m.schedule(it.id, Some(at)).await.unwrap();
    let row = m.get(it.id).unwrap();
    assert_eq!((row.state, row.scheduled_at, row.retry_at, row.error), (State::Queued, Some(at), None, None));
    srv.set(Config::new(SIZE));
    m.fill_slots_with_clock(|| at + 1).await;
    until(&m, it.id, |i| i.state == State::Done).await;
}

/// Fehlt solange das Laufwerk, bleibt der Grund stehen: Sonst liesse sich die Wartezeit nicht mehr ueberspringen.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn fehlendes_laufwerk_loescht_den_grund_nicht() {
    let srv = spawn(Config::new(SIZE)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = refused(&m, &srv, refuses(429, Some("3600"))).await;
    let free = ('E'..='Z').rev().find(|c| !Path::new(&format!("{c}:\\")).exists()).unwrap();
    let away = |n: &str| format!("{free}:\\weg\\{n}");
    let note = serde_json::json!({ "from": away("a"), "to": away("b"), "kind": "Part", "len": SIZE, "time": 1 }).to_string();
    let key = format!("umzug:{}", it.id);
    {
        let st = m.inner.store.lock().unwrap();
        let info = st.get(it.id).unwrap().info;
        st.set_path_and_info(it.id, Path::new(&away("a")), &info).unwrap();
    }
    m.set_note(&key, Some(&note)).unwrap();
    m.inner.away.lock().unwrap().insert(it.id);
    assert!(m.mend_items(&[it.id]).await.is_err());
    let row = m.get(it.id).unwrap();
    assert_eq!((row.error.as_deref(), row.retry_at), (Some(TEXT), it.retry_at));
    // Ist die Wartezeit um, fehlt nur noch das Laufwerk
    m.inner.store.lock().unwrap().defer(it.id, unix_seconds() - 1).unwrap();
    assert!(m.mend_items(&[it.id]).await.is_err());
    assert_eq!(m.get(it.id).unwrap().error.as_deref(), Some("Das Laufwerk mit der Datei ist nicht erreichbar."));
}

/// Ohne Teilbereiche beginnt jeder Versuch bei null: Was dabei ankommt, sind keine neuen Daten.
#[tokio::test(flavor = "multi_thread")]
async fn ohne_fortsetzen_gibt_velo_trotz_empfangener_daten_auf() {
    let size = 2 << 20;
    let slow = Config { throttle_bps: Some(512 * 1024), ranges: false, ..Config::new(size) };
    let srv = spawn(slow.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let it = m.add(&srv.url("/file"), AddOptions::default()).await.unwrap();
    for (busy, state, text) in [(5, State::Queued, TEXT), (MAX_BUSY, State::Failed, STILL_BUSY)] {
        m.inner.retries.lock().unwrap().insert(it.id, Retry { at: Instant::now(), tries: 0, busy });
        srv.set(Config { faults: vec![Fault::Drop(300 * 1024)], ..slow.clone() });
        let before = srv.stats.starts.lock().unwrap().len();
        {
            let st = m.inner.store.lock().unwrap();
            st.undefer(it.id).unwrap();
            st.set_state(it.id, State::Queued, None).unwrap();
        }
        m.fill_slots().await;
        let t = Instant::now();
        while srv.stats.starts.lock().unwrap().len() == before {
            assert!(t.elapsed() < Duration::from_secs(40), "es wird nichts geladen");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        srv.set(Config { faults: vec![Fault::Status(503)], retry_after: Some("3600".into()), ..slow.clone() });
        let row = until(&m, it.id, |i| i.state != State::Running).await;
        assert_eq!((row.state, row.error.as_deref()), (state, Some(text)), "{busy}");
        let counted = m.inner.retries.lock().unwrap().get(&it.id).map(|r| r.busy);
        assert_eq!(counted, (state == State::Queued).then_some(busy + 1));
    }
}

/// Nennt die Schnittstelle eines Hosters zu einem Serverfehler eine Zeit, ist das keine Frist:
/// Es zaehlt als Versuch, der Abstand waechst, und von Hand geht es sofort weiter.
#[tokio::test(flavor = "multi_thread")]
async fn serverfehler_des_hosters_mit_zeitangabe_ist_keine_frist() {
    let srv = spawn_pages(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    m.override_hoster("https://pixeldrain.com", &srv.url(""));
    let at = unix_seconds() + 600;
    let url = "https://pixeldrain.com/u/voll";
    for status in [408, 500, 502, 504] {
        let page = |s: &str| vec![Page::json("/api/file/voll/info", "{}").status(status).header("retry-after", s)];
        srv.set(page("3600"));
        let it = m.add(url, AddOptions { start: true, scheduled_at: Some(at), ..Default::default() }).await.unwrap();
        m.schedule(it.id, None).await.unwrap();
        m.fill_slots().await;
        let row = m.get(it.id).unwrap();
        assert_eq!((row.state, row.error.as_deref()), (State::Queued, Some(TEXT)), "{status}");
        assert!(waits(&row, 3600), "{status}: {row:?}");

        srv.set(page("0"));
        m.resume(it.id).await.unwrap();
        m.fill_slots().await;
        assert!(waits(&m.get(it.id).unwrap(), 0), "{status}: {:?}", m.get(it.id));
        m.fill_slots_with_clock(|| unix_seconds() + 100).await;
        let row = m.get(it.id).unwrap();
        assert!(waits(&row, 30), "{status}: {row:?}");
        m.remove(it.id, true).await.unwrap();
    }
}

fn open_many(dir: &Path, connections: u32) -> Manager {
    let s = Settings { max_parallel: 4, connections, auto_parallel: false, ..Settings::new(dir.join("dl")) };
    Manager::open(&dir.join("velo.db"), s).unwrap()
}

/// Server mit `max` Plaetzen, die ein Download alle belegt
async fn occupied(dir: &Path, max: usize) -> (TestServer, Manager, i64) {
    let srv = spawn(Config { max_conns: Some(max), throttle_bps: Some(512 * 1024), ..Config::new(24 << 20) }).await;
    let m = open_many(dir, max as u32);
    let opts = AddOptions { start: true, filename: Some("a.bin".into()), ..Default::default() };
    let a = m.add(&srv.url("/file?a"), opts).await.unwrap().id;
    let t = Instant::now();
    while m.tick(false).iter().find(|t| t.id == a).is_none_or(|t| t.connections < max)
        || srv.stats.active.load(Ordering::SeqCst) < max
    {
        assert!(t.elapsed() < Duration::from_secs(40), "A belegt nicht alle Plaetze");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    (srv, m, a)
}

/// Velo belegt den Server selbst: Der naechste Download bekommt trotzdem gleich seinen Teil.
#[tokio::test(flavor = "multi_thread")]
async fn eigene_downloads_geben_dem_naechsten_plaetze_ab() {
    let dir = tempfile::tempdir().unwrap();
    let (srv, m, a) = occupied(dir.path(), 4).await;
    let opts = AddOptions { start: true, filename: Some("b.bin".into()), ..Default::default() };
    let b = m.add(&srv.url("/file?b"), opts).await.unwrap().id;
    let t = Instant::now();
    loop {
        let ticks = m.tick(false);
        let conns = |id| ticks.iter().find(|t| t.id == id).map_or(0, |t| t.connections);
        if conns(a) >= 1 && conns(b) >= 2 {
            break;
        }
        assert_ne!(m.get(b).unwrap().error.as_deref(), Some(TEXT), "wartet auf den Server");
        assert!(t.elapsed() < Duration::from_secs(20), "{:?}", m.get(b));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    m.pause_all().await.unwrap();
}

/// Gibt es nur einen Platz, wartet der naechste, bis er frei ist. Das zaehlt nicht als Fehlversuch,
/// und die Abstaende wachsen nicht.
#[tokio::test(flavor = "multi_thread")]
async fn hinter_dem_eigenen_download_wartet_velo_ohne_aufzugeben() {
    let dir = tempfile::tempdir().unwrap();
    let (srv, m, a) = occupied(dir.path(), 1).await;
    let opts = AddOptions { start: true, filename: Some("b.bin".into()), ..Default::default() };
    let b = m.add(&srv.url("/file?b"), opts).await.expect("gehoert in die Liste").id;
    for _ in 0..3 {
        let row = m.get(b).unwrap();
        assert_eq!((row.state, row.error.as_deref()), (State::Queued, Some(TEXT)));
        assert!(waits(&row, EXTRA_RETRY as i64), "{row:?}");
        m.fill_slots_with_clock(|| unix_seconds() + 100).await;
        assert!(m.inner.retries.lock().unwrap().get(&b).is_none_or(|r| r.busy == 0));
    }
    m.pause(a).await.unwrap();
    srv.set(Config::new(SIZE));
    m.resume(b).await.unwrap();
    let done = until(&m, b, |i| i.state == State::Done).await;
    assert_eq!((done.filename.as_str(), sha256_file(Path::new(&done.path))), ("b.bin", expected_sha256(SIZE)));
}

/// Wartende Eintraege, die noch nie beim Server waren
async fn waiting(m: &Manager, srv: &TestServer, names: &[String]) -> Vec<i64> {
    let at = unix_seconds() + 600;
    let mut ids = Vec::new();
    for n in names {
        let opts = AddOptions { start: true, filename: Some(format!("{n}.bin")), scheduled_at: Some(at), ..Default::default() };
        ids.push(m.add(&srv.url(&format!("/file?{n}")), opts).await.unwrap().id);
    }
    let st = m.inner.store.lock().unwrap();
    ids.iter().for_each(|id| st.schedule(*id, None).unwrap());
    ids
}

/// Endet der eigene Download, geht es gleich weiter, auch wenn der Server ihn noch kurz mitzaehlt.
#[tokio::test(flavor = "multi_thread")]
async fn wird_der_eigene_platz_frei_startet_der_naechste_sofort() {
    let dir = tempfile::tempdir().unwrap();
    let (srv, m, a) = occupied(dir.path(), 1).await;
    let opts = AddOptions { start: true, filename: Some("b.bin".into()), ..Default::default() };
    let b = m.add(&srv.url("/file?b"), opts).await.unwrap().id;
    m.fill_slots().await;
    assert!(waits(&m.get(b).unwrap(), EXTRA_RETRY as i64), "{:?}", m.get(b));
    srv.set(Config { max_conns: Some(1), release_delay: Some(Duration::from_millis(1000)), ..Config::new(24 << 20) });
    m.pause(a).await.unwrap();
    let t = Instant::now();
    while m.get(b).unwrap().state == State::Queued {
        assert!(t.elapsed() < Duration::from_secs(20), "wartet noch: {:?}", m.get(b));
        m.tick(false);
        m.launch(unix_seconds());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    until(&m, b, |i| i.state == State::Done).await;
}

/// Ein voller Server wird nicht mit der ganzen Warteschlange abgefragt.
#[tokio::test(flavor = "multi_thread")]
async fn voller_server_wird_nicht_mit_allen_wartenden_abgefragt() {
    let dir = tempfile::tempdir().unwrap();
    let (srv, m, a) = occupied(dir.path(), 1).await;
    let names: Vec<_> = (0..20).map(|n| format!("n{n}")).collect();
    let ids = waiting(&m, &srv, &names).await;
    let before = asked(&srv);
    m.fill_slots().await;
    let first = asked(&srv) - before;
    m.fill_slots().await;
    let more = asked(&srv) - before - first;
    println!("{first} Anfragen, danach {more}");
    assert!((1..=12).contains(&first) && more == 0, "{first} Anfragen, danach {more}");
    // Jeder bleibt in der Schlange, und wird der Platz frei, laedt einer
    assert!(ids.iter().all(|id| m.get(*id).unwrap().state == State::Queued));
    m.pause(a).await.unwrap();
    m.fill_slots().await;
    assert!(ids.iter().any(|id| m.get(*id).unwrap().state == State::Running));
    m.pause_all().await.unwrap();
}

/// Lehnt der Server nur eine einzelne Datei ab, laden die anderen von dort weiter.
#[tokio::test(flavor = "multi_thread")]
async fn eine_abgelehnte_datei_haelt_die_anderen_nicht_auf() {
    let dir = tempfile::tempdir().unwrap();
    let t = Instant::now();
    let (srv, m, a) = occupied(dir.path(), 1).await;
    let slow = Config { throttle_bps: Some(512 * 1024), ..Config::new(24 << 20) };
    srv.set(Config { max_per_file: Some(1), ..slow });
    let ids = waiting(&m, &srv, &["a", "x", "y"].map(String::from)).await;
    let begun = t.elapsed();
    m.fill_slots().await;
    let state = |i: usize| m.get(ids[i]).unwrap().state;
    let a = m.get(a).unwrap();
    let why = format!("der laufende: {:?} mit {} Bytes, abgelehnt {}, {begun:?} bis {:?}", a.state, a.done, srv.stats.rejected.load(Ordering::SeqCst), t.elapsed());
    assert_eq!([state(0), state(1), state(2)], [State::Queued, State::Running, State::Running], "{why}");
    m.pause_all().await.unwrap();
}

/// Antwortet der Server beim Hinzufuegen nicht, faellt erst beim Start auf, dass es die Datei
/// schon gibt. Dann fragt der Eintrag nach, statt sie noch einmal zu laden.
#[tokio::test(flavor = "multi_thread")]
async fn schon_geladenes_wird_auch_hinter_dem_eigenen_download_erkannt() {
    let dir = tempfile::tempdir().unwrap();
    let srv = spawn(Config::new(SIZE)).await;
    let m = open_many(dir.path(), 1);
    let named = |n: &str| AddOptions { start: true, filename: Some(n.into()), ..Default::default() };
    let f = m.add(&srv.url("/file?token=1"), named("f.bin")).await.unwrap().id;
    until(&m, f, |i| i.state == State::Done).await;
    let g = m.add(&srv.url("/file?g"), named("g.bin")).await.unwrap().id;
    until(&m, g, |i| i.state == State::Done).await;
    m.remove(g, false).await.unwrap(); // nur aus der Liste

    srv.set(Config { max_conns: Some(1), throttle_bps: Some(512 * 1024), ..Config::new(24 << 20) });
    let a = m.add(&srv.url("/file?a"), named("a.bin")).await.unwrap().id;
    let t = Instant::now();
    while m.get(a).unwrap().state != State::Running || srv.stats.active.load(Ordering::SeqCst) < 1 {
        assert!(t.elapsed() < Duration::from_secs(40));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let mut again = Vec::new();
    for (url, name) in [("/file?token=2", "f.bin"), ("/file?g2", "g.bin"), ("/file?neu", "neu.bin")] {
        let (it, how) = m.add_or_reuse(&srv.url(url), named(name)).await.unwrap();
        assert_eq!((it.state, how), (State::Queued, Added::New));
        again.push(it.id);
    }
    srv.set(Config::new(SIZE));
    m.pause(a).await.unwrap();
    until(&m, again[2], |i| i.state == State::Done).await;
    for id in &again[..2] {
        let row = until(&m, *id, |i| !matches!(i.state, State::Queued | State::Running)).await;
        assert_eq!((row.state, row.done, row.error.as_deref()), (State::Paused, 0, Some(THERE)), "{row:?}");
        // Der Nutzer will sie trotzdem
        m.resume(*id).await.unwrap();
        until(&m, *id, |i| i.state == State::Done).await;
    }
}
