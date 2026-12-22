//! Neu laden in jedem Zustand, Vorhandenes am Ziel, Tempolimit und Autostart.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use velo_core::{AddOptions, Added, Item, LinkStatus, Manager, Settings};
use velo_store::{State, Store};
use velo_testserver::{Config, Page, TestServer, expected_sha256, sha256_file, spawn, spawn_pages};

const MB: u64 = 1 << 20;

fn open(dir: &Path, parallel: usize) -> Manager {
    let s = Settings { max_parallel: parallel, auto_parallel: false, ..Settings::new(dir.to_path_buf()) };
    Manager::open(&dir.join("velo.db"), s).unwrap()
}

async fn server(size: u64, bps: Option<u64>) -> TestServer {
    let mut cfg = Config::new(size);
    cfg.throttle_bps = bps;
    spawn(cfg).await
}

fn start(name: &str) -> AddOptions {
    AddOptions { start: true, filename: Some(name.into()), ..Default::default() }
}

async fn until(m: &Manager, id: i64, pred: impl Fn(&Item) -> bool) -> Item {
    let t = Instant::now();
    loop {
        m.tick(false);
        let it = m.get(id).unwrap();
        if pred(&it) {
            return it;
        }
        assert!(t.elapsed() < Duration::from_secs(30), "{it:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn part(it: &Item) -> PathBuf {
    velo_engine::part_path(Path::new(&it.path))
}

fn sent(srv: &TestServer) -> u64 {
    srv.stats.bytes_sent.load(Ordering::SeqCst)
}

#[tokio::test(flavor = "multi_thread")]
async fn neu_laden_verwirft_angefangenes_und_beginnt_von_vorn() {
    let size = 4 * MB;
    for zustand in [State::Running, State::Paused] {
        let srv = server(size, Some(MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let m = open(dir.path(), 2);
        let it = m.add(&srv.url("/file"), start("a.bin")).await.unwrap();
        until(&m, it.id, |i| part(i).exists()).await;
        while sent(&srv) < size / 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if zustand == State::Paused {
            m.pause(it.id).await.unwrap();
            assert!(m.get(it.id).unwrap().done > 0);
        }
        let before = sent(&srv);
        m.redownload_items(&[it.id]).await.unwrap();
        // Auch der zuletzt gemeldete Stand gehoert zum neuen Anlauf
        assert!(m.tick(false).iter().all(|t| t.id != it.id || t.state == State::Running), "{zustand:?}");
        let end = until(&m, it.id, |i| i.state == State::Done).await;
        assert_eq!((end.path.as_str(), end.done), (it.path.as_str(), size), "{zustand:?}");
        assert!(sent(&srv) - before >= size, "{zustand:?}: nicht von vorn");
        assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size));
        assert!(!part(&it).exists());
    }
}

/// Auch Fertiges und Gescheitertes, mehrere auf einmal. Was nicht gemeint ist, bleibt.
#[tokio::test(flavor = "multi_thread")]
async fn neu_laden_mehrerer_in_jedem_zustand() {
    let datei = |path: &str, body: &[u8]| Page::file(path, "x.bin", body);
    let srv = spawn_pages(vec![datei("/fertig.bin", b"alt"), datei("/fehler.bin", b"geht"), datei("/rest.bin", b"rest")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let fertig = m.add(&srv.url("/fertig.bin"), start("fertig.bin")).await.unwrap();
    until(&m, fertig.id, |i| i.state == State::Done).await;
    let still = |name: &str| AddOptions { start: false, ..start(name) };
    let fehler = m.add(&srv.url("/fehler.bin"), still("fehler.bin")).await.unwrap();
    let rest = m.add(&srv.url("/rest.bin"), still("rest.bin")).await.unwrap();
    srv.set(vec![datei("/fertig.bin", b"neu!")]);
    m.resume(fehler.id).await.unwrap();
    until(&m, fehler.id, |i| i.state == State::Failed).await;

    srv.set(vec![datei("/fertig.bin", b"neu!"), datei("/fehler.bin", b"geht")]);
    m.redownload_items(&[fertig.id, fehler.id]).await.unwrap();
    for (it, inhalt) in [(&fertig, b"neu!"), (&fehler, b"geht")] {
        let end = until(&m, it.id, |i| i.state == State::Done).await;
        assert_eq!(std::fs::read(&end.path).unwrap(), inhalt);
        assert_eq!((end.path.as_str(), end.error), (it.path.as_str(), None));
    }
    assert_eq!(m.get(rest.id).unwrap().state, State::Paused);
}

/// Fehlt das VPN, laedt ohnehin nichts: Dann darf auch nichts verworfen werden.
#[tokio::test(flavor = "multi_thread")]
async fn neu_laden_ohne_vpn_behaelt_das_geladene() {
    let size = 4 * MB;
    let srv = server(size, Some(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 2);
    let it = m.add(&srv.url("/file"), start("a.bin")).await.unwrap();
    while sent(&srv) < size / 2 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    m.pause(it.id).await.unwrap();
    m.set_resolver(|_| None);
    m.set_settings(Settings { interface: Some("vpn0".into()), ..m.settings() }).await.unwrap();
    let before = m.get(it.id).unwrap();
    assert!(m.redownload_items(&[it.id]).await.unwrap_err().to_string().contains("vpn0"));
    let after = m.get(it.id).unwrap();
    assert_eq!((after.state, after.done), (State::Paused, before.done));
    assert!(before.done > 0 && part(&it).exists());
}

/// Ein einzelner startet sofort, wie beim Fortsetzen. Mehrere stellen sich nur an.
#[tokio::test(flavor = "multi_thread")]
async fn einzeln_neu_laden_startet_sofort() {
    let srv = server(16 * MB, Some(MB / 4)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 1);
    let a = m.add(&srv.url("/file"), start("a.bin")).await.unwrap();
    until(&m, a.id, |i| i.state == State::Running).await;
    let b = m.add(&srv.url("/file"), AddOptions { start: false, ..start("b.bin") }).await.unwrap();
    let c = m.add(&srv.url("/file"), start("c.bin")).await.unwrap();
    m.redownload_items(&[b.id]).await.unwrap();
    until(&m, b.id, |i| i.state == State::Running).await;
    assert_eq!(m.get(a.id).unwrap().state, State::Queued);
    assert_eq!(m.get(c.id).unwrap().state, State::Queued);
    m.redownload_items(&[a.id, c.id]).await.unwrap();
    m.fill_slots().await;
    assert_eq!(m.get(b.id).unwrap().state, State::Running, "verdraengt niemanden");
}

/// Die alte Datei ist weg und ihr Name gehoert inzwischen einem unfertigen Download: Beide
/// schrieben sonst in dieselbe Teildatei.
#[tokio::test(flavor = "multi_thread")]
async fn neu_laden_teilt_nie_die_teildatei_eines_anderen() {
    let srv = spawn_pages(vec![Page::file("/1", "a.bin", b"eins"), Page::file("/2", "a.bin", b"zwei")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let alt = m.add(&srv.url("/1"), start("a.bin")).await.unwrap();
    until(&m, alt.id, |i| i.state == State::Done).await;
    std::fs::remove_file(&alt.path).unwrap();
    let neu = m.add(&srv.url("/2"), AddOptions { start: false, ..start("a.bin") }).await.unwrap();
    assert_eq!(neu.path, alt.path);
    m.redownload_items(&[alt.id]).await.unwrap();
    let alt = until(&m, alt.id, |i| i.state == State::Done).await;
    m.resume(neu.id).await.unwrap();
    let neu = until(&m, neu.id, |i| i.state == State::Done).await;
    assert_ne!(neu.path, alt.path);
    assert_eq!(std::fs::read(&alt.path).unwrap(), b"eins");
    assert_eq!(std::fs::read(&neu.path).unwrap(), b"zwei");
}

async fn finished(m: &Manager, url: &str, name: &str) -> Item {
    let it = m.add(url, start(name)).await.unwrap();
    until(m, it.id, |i| i.state == State::Done).await
}

/// `finished_at` zaehlt in Sekunden
async fn next_second() {
    tokio::time::sleep(Duration::from_millis(1100)).await;
}

/// Die eigene Datei ist weg und ihr Name neu vergeben: Was jetzt dort liegt, gehoert einem anderen
/// Download oder dem Nutzer und bleibt.
#[tokio::test(flavor = "multi_thread")]
async fn neu_laden_ueberschreibt_nie_fremde_fertige_dateien() {
    let read = |it: &Item| std::fs::read(&it.path).unwrap();
    for (fremd, weg) in [(b"zweizwei".as_slice(), false), (b"zwei", false), (b"zwei", true)] {
        let srv = spawn_pages(vec![
            Page::file("/1", "a.bin", b"eins").header("ETag", "\"1\""),
            Page::file("/2", "a.bin", fremd).header("ETag", "\"2\""),
        ])
        .await;
        let dir = tempfile::tempdir().unwrap();
        let m = open(dir.path(), 4);
        let a = finished(&m, &srv.url("/1"), "a.bin").await;
        std::fs::remove_file(&a.path).unwrap();
        next_second().await;
        let b = finished(&m, &srv.url("/2"), "a.bin").await;
        assert_eq!(b.path, a.path);
        if weg {
            // Nur aus der Liste, die Datei bleibt
            m.remove(b.id, false).await.unwrap();
        }
        m.redownload_items(&[a.id]).await.unwrap();
        let new = until(&m, a.id, |i| i.state == State::Done).await;
        assert!(new.path.ends_with("a (1).bin"), "{}", new.path);
        assert_eq!((read(&new).as_slice(), read(&b).as_slice()), (b"eins".as_slice(), fremd));
    }

    // Vom Nutzer selbst abgelegt
    let srv = spawn_pages(vec![Page::file("/1", "a.bin", b"eins")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let a = finished(&m, &srv.url("/1"), "a.bin").await;
    std::fs::write(&a.path, "eigene Datei").unwrap();
    m.redownload_items(&[a.id]).await.unwrap();
    let new = until(&m, a.id, |i| i.state == State::Done).await;
    assert_eq!((read(&new).as_slice(), read(&a).as_slice()), (b"eins".as_slice(), b"eigene Datei".as_slice()));
}

/// Beide am selben Ort und beide gemeint: Der Besitzer der Datei behaelt den Namen.
#[tokio::test(flavor = "multi_thread")]
async fn neu_laden_laesst_dem_besitzer_seinen_namen() {
    let srv = spawn_pages(vec![Page::file("/1", "a.bin", b"eins"), Page::file("/2", "a.bin", b"zweizwei")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let a = finished(&m, &srv.url("/1"), "a.bin").await;
    std::fs::remove_file(&a.path).unwrap();
    next_second().await;
    let b = finished(&m, &srv.url("/2"), "a.bin").await;
    srv.set(vec![Page::file("/1", "a.bin", b"eins neu"), Page::file("/2", "a.bin", b"zwei neu")]);
    m.redownload_items(&[a.id, b.id]).await.unwrap();
    let new = until(&m, a.id, |i| i.state == State::Done).await;
    let same = until(&m, b.id, |i| i.state == State::Done).await;
    assert!(new.path.ends_with("a (1).bin"), "{}", new.path);
    assert_eq!(same.path, b.path);
    assert_eq!(std::fs::read(&new.path).unwrap(), b"eins neu");
    assert_eq!(std::fs::read(&same.path).unwrap(), b"zwei neu");
}

/// Der andere Eintrag ohne Datei ist nur noch aus der Liste verschwunden: kein Grund auszuweichen.
#[tokio::test(flavor = "multi_thread")]
async fn neu_laden_nach_dem_entfernen_eines_veralteten_eintrags() {
    let srv = spawn_pages(vec![Page::file("/1", "a.bin", b"eins"), Page::file("/2", "a.bin", b"zweizwei")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let a = finished(&m, &srv.url("/1"), "a.bin").await;
    std::fs::remove_file(&a.path).unwrap();
    let b = finished(&m, &srv.url("/2"), "a.bin").await;
    m.remove(a.id, false).await.unwrap();
    m.redownload_items(&[b.id]).await.unwrap();
    assert_eq!(until(&m, b.id, |i| i.state == State::Done).await.path, b.path);
}

/// Zwei Links, ein Dateiname, beide „Ersetzen“: Nur einer kann die alte Datei ersetzen, der andere
/// laedt daneben. Derselbe Link oder dieselbe Datei kommt weiter nicht doppelt.
#[tokio::test(flavor = "multi_thread")]
async fn ersetzen_verwirft_keinen_gleichnamigen_link() {
    let file = |path: &str, body: &[u8]| Page::file(path, "a.bin", body);
    let srv = spawn_pages(vec![file("/1", b"eins"), file("/2", b"zweizwei"), file("/1-kopie", b"eins")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    std::fs::write(dir.path().join("a.bin"), "alt").unwrap();
    let replace = |go| AddOptions { replace: true, start: go, ..start("a.bin") };
    let (a, how) = m.add_or_reuse(&srv.url("/1"), replace(false)).await.unwrap();
    assert_eq!(how, Added::New);
    for url in ["/1", "/1-kopie"] {
        let (same, how) = m.add_or_reuse(&srv.url(url), replace(false)).await.unwrap();
        assert_eq!((same.id, how), (a.id, Added::Already), "{url}");
    }
    let (b, how) = m.add_or_reuse(&srv.url("/2"), replace(true)).await.unwrap();
    assert_eq!(how, Added::New);
    let b = until(&m, b.id, |i| i.state == State::Done).await;
    assert_eq!(std::fs::read(&a.path).unwrap(), b"alt", "bis der Ersatz fertig ist");
    m.resume(a.id).await.unwrap();
    let a = until(&m, a.id, |i| i.state == State::Done).await;
    assert_eq!(std::fs::read(dir.path().join("a.bin")).unwrap(), b"eins");
    assert_eq!((a.path.ends_with("a.bin"), b.path.ends_with("a (1).bin")), (true, true));
    assert_eq!(std::fs::read(&b.path).unwrap(), b"zweizwei");
}

/// Ohne Groesse ist unklar, ob es dieselbe Datei ist: lieber beide laden als eine verlieren.
#[tokio::test(flavor = "multi_thread")]
async fn ersetzen_mit_termin_verwirft_keinen_gleichnamigen_link() {
    let srv = spawn_pages(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    std::fs::write(dir.path().join("a.bin"), "alt").unwrap();
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64 + 3600;
    let opts = || AddOptions { replace: true, scheduled_at: Some(at), ..start("a.bin") };
    let (a, _) = m.add_or_reuse(&srv.url("/1"), opts()).await.unwrap();
    let (b, how) = m.add_or_reuse(&srv.url("/2"), opts()).await.unwrap();
    assert_eq!(how, Added::New);
    assert_ne!((a.id, &a.path), (b.id, &b.path));
}

/// „Ersetzen“ gilt der Datei, die dort liegt, egal wem sie gehoert. Nimmt den Eintrag, der zuletzt
/// dorthin geladen hat, nicht einen, dessen Datei laengst weg ist.
#[tokio::test(flavor = "multi_thread")]
async fn ersetzen_trifft_den_eintrag_der_vorhandenen_datei() {
    let file = |path: &str, body: &[u8]| Page::file(path, "a.bin", body);
    let srv = spawn_pages(vec![file("/1", b"eins"), file("/2", b"zweizwei"), file("/3", b"dreidreidrei")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let old = finished(&m, &srv.url("/1"), "a.bin").await;
    std::fs::remove_file(&old.path).unwrap();
    // Derselbe Eintrag laedt zuletzt, steht aber weiter hinten in der Liste
    let other = finished(&m, &srv.url("/2"), "a.bin").await;
    std::fs::remove_file(&other.path).unwrap();
    next_second().await;
    m.redownload_items(&[old.id]).await.unwrap();
    until(&m, old.id, |i| i.state == State::Done).await;
    let opts = AddOptions { replace: true, ..start("a.bin") };
    let (it, how) = m.add_or_reuse(&srv.url("/3"), opts).await.unwrap();
    assert_eq!((it.id, how, &it.path), (old.id, Added::New, &old.path));
    until(&m, it.id, |i| i.state == State::Done).await;
    assert_eq!(std::fs::read(&it.path).unwrap(), b"dreidreidrei");
}

/// Kam der Download ueber den Browser, holt der Browser auch den frischen Link.
#[tokio::test(flavor = "multi_thread")]
async fn neu_laden_mit_frischem_link_aus_dem_browser() {
    let srv = spawn_pages(vec![Page::file("/alt", "a.bin", b"alt"), Page::file("/neu", "b.bin", b"frisch").needs_cookie("k=1")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let it = m.add(&srv.url("/alt"), start("a.bin")).await.unwrap();
    until(&m, it.id, |i| i.state == State::Done).await;
    assert_eq!(m.browser_page(it.id).unwrap(), None);
    m.set_page(it.id, "https://hoster.example/datei").unwrap();
    assert_eq!(m.browser_page(it.id).unwrap().as_deref(), Some("https://hoster.example/datei"));

    // Taugt der neue Link nichts, bleibt alles, wie es ist
    assert!(m.redownload_from(it.id, &srv.url("/gibtsnicht"), &[]).await.is_err());
    assert_eq!(m.get(it.id).unwrap().state, State::Done);

    let cookie = [("Cookie".to_string(), "k=1".to_string())];
    let same = m.redownload_from(it.id, &srv.url("/neu"), &cookie).await.unwrap();
    assert_eq!((same.id, same.path.as_str()), (it.id, it.path.as_str()));
    until(&m, it.id, |i| i.state == State::Done).await;
    assert_eq!(std::fs::read(&it.path).unwrap(), b"frisch");
    assert!(m.browser_page(it.id).unwrap().is_some(), "gilt auch fuers naechste Mal");
}

/// Scheitert ein Start daran, dass es nur im Browser geht, fuehrt „Neu laden“ dorthin.
#[tokio::test(flavor = "multi_thread")]
async fn start_der_nur_im_browser_geht_nennt_seine_seite() {
    let srv = spawn_pages(vec![Page::file("/x", "a.bin", b"da")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let it = m.add(&srv.url("/x"), AddOptions { start: false, ..start("a.bin") }).await.unwrap();
    srv.set(vec![Page::html("/x", "<p>nichts</p>")]);
    m.resume(it.id).await.unwrap();
    let row = until(&m, it.id, |i| i.state == State::Failed).await;
    assert!(row.error.unwrap().contains("Browser"));
    assert_eq!(m.browser_page(it.id).unwrap(), Some(srv.url("/x")));
}

#[tokio::test(flavor = "multi_thread")]
async fn vorhandenes_am_ziel() {
    let srv = spawn_pages(vec![Page::file("/a", "a.bin", b"neu")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let path = |name: &str| dir.path().join(name);
    std::fs::write(path("da.bin"), b"12345").unwrap();
    std::fs::create_dir(path("ordner")).unwrap();
    // Platzhalter eines unfertigen Eintrags ist keine vorhandene Datei
    m.add(&srv.url("/a"), AddOptions { start: false, ..start("wartet.bin") }).await.unwrap();
    assert!(path("wartet.bin").exists());
    let found = m.existing_files(&["DA.bin", "fehlt.bin", "ordner", "wartet.bin"].map(path)).unwrap();
    assert_eq!(found, [Some(5), None, None, None]);

    // Umbenennen: immer ein neuer Eintrag, auch wenn Velo die Datei schon kennt
    let first = m.add(&srv.url("/a"), start("a.bin")).await.unwrap();
    until(&m, first.id, |i| i.state == State::Done).await;
    let second = m.add(&srv.url("/a"), start("a.bin")).await.unwrap();
    assert!(second.path.ends_with("a (1).bin"), "{}", second.path);
}

/// Weg von „Automatisch“ im LinkGrabber: Der Name war belegt, der Link laedt unter anderem Namen.
/// Noch einmal hinzugefuegt setzt er fort oder wird erkannt.
#[tokio::test(flavor = "multi_thread")]
async fn automatisch_laedt_umbenanntes_nicht_doppelt() {
    let srv = spawn_pages(vec![Page::file("/a", "a.bin", b"neu")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    std::fs::write(dir.path().join("a.bin"), "eine andere").unwrap();
    let url = srv.url("/a");
    let (it, _) = m.add_or_reuse(&url, AddOptions::default()).await.unwrap();
    assert!(it.path.ends_with("a (1).bin"), "{}", it.path);
    let opts = || AddOptions { start: true, ..Default::default() };
    let (same, how) = m.add_or_reuse(&url, opts()).await.unwrap();
    assert_eq!((same.id, how), (it.id, Added::Resumed));
    until(&m, it.id, |i| i.state == State::Done).await;
    let (same, how) = m.add_or_reuse(&url, opts()).await.unwrap();
    assert_eq!((same.id, how), (it.id, Added::Already));
    assert_eq!(m.list().unwrap().len(), 1);
}

/// Bis 0.5.3 blieben unsichtbare Zeichen im Namen. Solche Eintraege laden trotzdem nicht doppelt.
#[tokio::test(flavor = "multi_thread")]
async fn alte_eintraege_mit_getarntem_namen_werden_erkannt() {
    let srv = spawn_pages(vec![Page::file("/a", "a.bin", b"neu"), Page::file("/b", "b.bin", b"neu")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let it = m.add(&srv.url("/a"), start("a.bin")).await.unwrap();
    until(&m, it.id, |i| i.state == State::Done).await;
    let alt = dir.path().join("a\u{200f}.bin");
    std::fs::rename(&it.path, &alt).unwrap();
    let st = velo_store::Store::open(&dir.path().join("velo.db")).unwrap();
    let mut info = st.get(it.id).unwrap().info;
    info.filename = "a\u{200f}.bin".into();
    st.set_path_and_info(it.id, &alt, &info).unwrap();
    let (same, how) = m.add_or_reuse(&srv.url("/b"), start("a\u{200f}.bin")).await.unwrap();
    assert_eq!((same.id, how), (it.id, Added::Already));
}

/// Dasselbe ohne Eintrag in der Liste: Der Vermerk nennt noch den alten Namen.
#[tokio::test(flavor = "multi_thread")]
async fn entfernte_dateien_mit_getarntem_namen_werden_erkannt() {
    let srv = spawn_pages(vec![Page::file("/a", "A.bin", b"neu")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let it = m.add(&srv.url("/a"), start("A.bin")).await.unwrap();
    until(&m, it.id, |i| i.state == State::Done).await;
    let alt = dir.path().join("A\u{200f}.bin");
    std::fs::rename(&it.path, &alt).unwrap();
    let st = Store::open(&dir.path().join("velo.db")).unwrap();
    let info = st.get(it.id).unwrap().info;
    st.set_path_and_info(it.id, &alt, &info).unwrap();
    m.remove(it.id, false).await.unwrap();
    assert!(alt.exists() && m.list().unwrap().is_empty());
    let (same, how) = m.add_or_reuse(&srv.url("/a"), AddOptions { start: true, ..Default::default() }).await.unwrap();
    assert_eq!((Path::new(&same.path), how), (alt.as_path(), Added::Already));
}

/// Der Nutzer ersetzt im Browser die Datei mit dem unsichtbaren Zeichen, nicht die gleich aussehende daneben.
#[tokio::test(flavor = "multi_thread")]
async fn ersetzen_trifft_die_gewaehlte_datei_auch_mit_getarntem_namen() {
    let srv = spawn_pages(vec![Page::file("/a", "Film.rar", b"neu")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let (gewaehlt, fremd) = (dir.path().join("Film\u{200b}.rar"), dir.path().join("Film.rar"));
    std::fs::write(&gewaehlt, "alt").unwrap();
    std::fs::write(&fremd, "fremd").unwrap();
    let opts = AddOptions { replace: true, exact_name: true, ..start("Film\u{200b}.rar") };
    let (it, how) = m.add_or_reuse(&srv.url("/a"), opts).await.unwrap();
    assert_eq!(how, Added::New);
    until(&m, it.id, |i| i.state == State::Done).await;
    assert_eq!(std::fs::read(&fremd).unwrap(), b"fremd");
    assert_eq!(std::fs::read(&gewaehlt).unwrap(), b"neu");
}

/// „Ersetzen“ mit Starttermin: Fertiges am selben Ort laedt erst zum Termin neu.
#[tokio::test(flavor = "multi_thread")]
async fn ersetzen_haelt_den_starttermin_ein() {
    let srv = spawn_pages(vec![Page::file("/a", "a.bin", b"neu")]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let it = m.add(&srv.url("/a"), start("a.bin")).await.unwrap();
    until(&m, it.id, |i| i.state == State::Done).await;
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64 + 3600;
    let opts = AddOptions { replace: true, scheduled_at: Some(at), ..start("a.bin") };
    let (same, how) = m.add_or_reuse(&srv.url("/a"), opts).await.unwrap();
    assert_eq!((same.id, how, same.scheduled_at), (it.id, Added::New, Some(at)));
    m.fill_slots().await;
    assert_eq!(m.get(it.id).unwrap().state, State::Queued);
    assert_eq!(std::fs::read(&it.path).unwrap(), b"neu");
}

#[tokio::test(flavor = "multi_thread")]
async fn tempolimit_ueberlebt_den_neustart() {
    let dir = tempfile::tempdir().unwrap();
    let rate = |m: &Manager| m.engine().global_limiter().rate();
    let m = open(dir.path(), 4);
    assert_eq!(rate(&m), 0);
    m.set_settings(Settings { limit_bps: 7 * MB / 2, ..m.settings() }).await.unwrap();
    assert_eq!(rate(&m), 7 * MB / 2, "gilt sofort");
    drop(m);
    let m = open(dir.path(), 4);
    assert_eq!((m.settings().limit_bps, rate(&m)), (7 * MB / 2, 7 * MB / 2));
    m.set_settings(Settings { limit_bps: 0, ..m.settings() }).await.unwrap();
    assert_eq!(rate(&m), 0);
}

/// Neue Installation: nicht ungefragt mit Windows starten. Wer Velo schon hat, behaelt seinen Stand,
/// auch wenn er nie etwas eingestellt hat und es deshalb nirgends steht.
#[tokio::test]
async fn autostart_nur_bei_neuer_installation_aus() {
    let neu = tempfile::tempdir().unwrap();
    for _ in 0..2 {
        assert!(!open(neu.path(), 4).settings().autostart, "auch beim zweiten Start");
    }
    let alt = tempfile::tempdir().unwrap();
    drop(Store::open(&alt.path().join("velo.db")).unwrap());
    let m = open(alt.path(), 4);
    assert!(m.settings().autostart, "lief bisher mit Windows mit");
    m.set_settings(Settings { autostart: false, ..m.settings() }).await.unwrap();
    drop(m);
    assert!(!open(alt.path(), 4).settings().autostart, "abgeschaltet bleibt abgeschaltet");
}

/// Videoseiten werden wie jede Webseite gefragt. Ohne VPN geht auch dorthin nichts hinaus.
#[tokio::test]
async fn videoseiten_werden_nicht_ungeprueft_abgewiesen() {
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    m.set_resolver(|_| None);
    m.set_settings(Settings { interface: Some("vpn0".into()), ..m.settings() }).await.unwrap();
    let c = m.check_link("https://youtu.be/dQw4w9WgXcQ").await;
    assert_eq!(c.status, LinkStatus::Offline);
    assert!(c.message.unwrap().contains("vpn0"));
    // Ein Stream ist nur eine Liste von Stuecken: dafuer fehlt das Modul, keine Abfrage
    let c = m.check_link("https://cdn.example.com/live/master.m3u8").await;
    assert_eq!(c.status, LinkStatus::Unsupported);
}

#[tokio::test]
async fn magnet_links_nennen_den_grund() {
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 4);
    let e = m.add_or_reuse("magnet:?xt=urn:btih:abc&dn=Film", start("Film")).await.unwrap_err();
    assert_eq!(e.to_string(), "Magnet-Links kann Velo noch nicht laden.");
    assert!(m.list().unwrap().is_empty());
}
