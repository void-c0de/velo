//! Manager-Tests gegen den lokalen Testserver.

use std::time::Duration;

use velo_core::{AddOptions, Manager, Settings, unique_path};
use velo_store::State;
use velo_testserver::{Config, expected_sha256, sha256_file, spawn};

const MB: u64 = 1 << 20;

fn settings(dir: &std::path::Path, max_parallel: usize) -> Settings {
    Settings { max_parallel, ..Settings::new(dir.to_path_buf()) }
}

/// Ruft `tick` auf, bis `pred` erfuellt ist (max. 30 s).
async fn wait_until(m: &Manager, id: i64, pred: impl Fn(State, u64) -> bool) {
    for _ in 0..3000 {
        m.tick(false);
        let it = m.get(id).unwrap();
        if pred(it.state, it.done) {
            return;
        }
        // laufende Downloads: Fortschritt aus dem Live-Status
        if m.tick(false).into_iter().any(|t| t.id == id && pred(t.state, t.done)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("Bedingung fuer Download {id} nicht erreicht, Stand: {:?}", m.get(id).unwrap());
}

fn start() -> AddOptions {
    AddOptions { start: true, ..Default::default() }
}

#[tokio::test(flavor = "multi_thread")]
async fn download_wird_fertig_und_gespeichert() {
    let size = 5 * MB + 7;
    let srv = spawn(Config::new(size)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 3)).unwrap();
    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    assert_eq!(it.filename, "file");
    wait_until(&m, it.id, |s, _| s == State::Done).await;
    let it = m.get(it.id).unwrap();
    assert_eq!(it.done, size);
    assert_eq!(sha256_file(std::path::Path::new(&it.path)), expected_sha256(size));
}

#[tokio::test(flavor = "multi_thread")]
async fn warteschlange_haelt_max_parallel_ein() {
    let size = 2 * MB;
    let mut cfg = Config::new(size);
    cfg.throttle_bps = Some(2 * MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(m.add(&srv.url("/file"), start()).await.unwrap().id);
    }
    // gleicher Name -> eindeutige Pfade
    let paths: std::collections::HashSet<String> = ids.iter().map(|&i| m.get(i).unwrap().path).collect();
    assert_eq!(paths.len(), 4, "{paths:?}");

    let mut max_running = 0;
    for _ in 0..3000 {
        m.tick(false);
        let items = m.list().unwrap();
        let running = items.iter().filter(|i| i.state == State::Running).count();
        max_running = max_running.max(running);
        if items.iter().all(|i| i.state == State::Done) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(max_running, 2, "max. 2 gleichzeitig erwartet");
    for id in ids {
        let it = m.get(id).unwrap();
        assert_eq!(it.state, State::Done, "{it:?}");
        assert_eq!(sha256_file(std::path::Path::new(&it.path)), expected_sha256(size));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_fortsetzen_und_neustart() {
    let size = 12 * MB;
    let mut cfg = Config::new(size);
    cfg.throttle_bps = Some(MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velo.db");

    let id = {
        let m = Manager::open(&db, settings(dir.path(), 3)).unwrap();
        let id = m.add(&srv.url("/file"), start()).await.unwrap().id;
        wait_until(&m, id, |_, done| done > size / 4).await;
        m.pause(id).await.unwrap();
        let it = m.get(id).unwrap();
        assert_eq!(it.state, State::Paused);
        assert!(it.done > size / 4 && it.done < size, "done = {}", it.done);
        id
    }; // Manager weg = App beendet

    // Neustart der App: Download ist pausiert, Fortsetzen laedt nur den Rest
    let m = Manager::open(&db, settings(dir.path(), 3)).unwrap();
    let before = m.get(id).unwrap();
    assert_eq!(before.state, State::Paused);
    let sent_before = srv.stats.requests.load(std::sync::atomic::Ordering::SeqCst);
    m.resume(id).await.unwrap();
    wait_until(&m, id, |s, _| s == State::Done).await;
    let it = m.get(id).unwrap();
    assert_eq!(sha256_file(std::path::Path::new(&it.path)), expected_sha256(size));
    assert!(srv.stats.requests.load(std::sync::atomic::Ordering::SeqCst) > sent_before);
}

#[tokio::test(flavor = "multi_thread")]
async fn crash_ohne_pause_setzt_vom_letzten_checkpoint_fort() {
    let size = 12 * MB;
    let mut cfg = Config::new(size);
    cfg.throttle_bps = Some(MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velo.db");

    let (id, saved) = {
        let m = Manager::open(&db, settings(dir.path(), 3)).unwrap();
        let id = m.add(&srv.url("/file"), start()).await.unwrap().id;
        wait_until(&m, id, |_, done| done > size / 3).await;
        m.checkpoint_all().await; // passiert in der App jede Sekunde
        let saved = m.get(id).unwrap().done;
        // "Absturz": kein pause(), der Manager wird einfach verworfen
        (id, saved)
    };
    assert!(saved > 0);
    tokio::time::sleep(Duration::from_millis(200)).await;

    let m = Manager::open(&db, settings(dir.path(), 3)).unwrap();
    let it = m.get(id).unwrap();
    assert_eq!(it.state, State::Queued, "laeuft nach dem Neustart von selbst weiter");
    assert_eq!(it.done, saved);
    m.fill_slots().await;
    wait_until(&m, id, |s, _| s == State::Done).await;
    assert_eq!(sha256_file(std::path::Path::new(&m.get(id).unwrap().path)), expected_sha256(size));
}

#[test]
fn eindeutige_dateinamen() {
    let dir = tempfile::tempdir().unwrap();
    let a = unique_path(dir.path(), "x.zip");
    std::fs::write(&a, b"").unwrap();
    let b = unique_path(dir.path(), "x.zip");
    assert!(b.ends_with("x (1).zip"));
    std::fs::write(&b, b"").unwrap();
    assert!(unique_path(dir.path(), "x.zip").ends_with("x (2).zip"));
    assert!(unique_path(dir.path(), "noext").ends_with("noext"));
}

#[tokio::test(flavor = "multi_thread")]
async fn kill_switch_bei_verlorener_schnittstelle() {
    use std::net::IpAddr;
    use std::sync::{Arc, Mutex};
    use std::sync::atomic::Ordering;

    let size = 6 * MB;
    let mut cfg = Config::new(size);
    cfg.throttle_bps = Some(MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let mut s = settings(dir.path(), 2);
    s.interface = Some("vpn0".into());
    let m = Manager::open(&dir.path().join("velo.db"), s).unwrap();
    // simuliertes VPN: Adresse da oder weg
    let lo: IpAddr = "127.0.0.1".parse().unwrap();
    let vpn = Arc::new(Mutex::new(Some(lo)));
    let v2 = vpn.clone();
    m.set_resolver(move |name| if name == "vpn0" { *v2.lock().unwrap() } else { None });

    let st = m.check_network().await;
    assert!(!st.blocked);
    assert_eq!(st.ip, Some(lo));
    assert_eq!(m.engine().bind(), Some(lo), "Engine nicht gebunden");

    let it = m.add(&srv.url("/file"), start()).await.unwrap();
    wait_until(&m, it.id, |s, d| s == State::Running && d > MB / 2).await;

    // VPN faellt weg: alles stoppen, nichts darf weiterlaufen
    *vpn.lock().unwrap() = None;
    let st = m.check_network().await;
    assert!(st.blocked);
    let row = m.get(it.id).unwrap();
    assert_eq!(row.state, State::Queued);
    assert!(row.error.as_deref().unwrap_or("").contains("vpn0"), "Fehlertext: {:?}", row.error);
    for _ in 0..100 {
        if srv.stats.active.load(Ordering::SeqCst) == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(srv.stats.active.load(Ordering::SeqCst), 0, "Verbindungen laufen weiter");
    let before = srv.stats.requests.load(Ordering::SeqCst);

    // waehrenddessen: keine neuen Downloads, kein Kontakt zum Server
    assert!(m.add(&srv.url("/file"), start()).await.is_err(), "Hinzufuegen trotz Kill-Switch");
    m.fill_slots().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    m.tick(false);
    assert_eq!(srv.stats.requests.load(Ordering::SeqCst), before, "Anfrage trotz Kill-Switch");

    // VPN wieder da: Download setzt fort und wird korrekt fertig
    *vpn.lock().unwrap() = Some(lo);
    assert!(!m.check_network().await.blocked);
    wait_until(&m, it.id, |s, _| s == State::Done).await;
    let row = m.get(it.id).unwrap();
    assert_eq!(sha256_file(std::path::Path::new(&row.path)), expected_sha256(size));
    assert_eq!(row.error, None);
}

/// Server drosselt pro Datei und es wartet noch etwas: Velo startet von selbst mehr.
#[tokio::test(flavor = "multi_thread")]
async fn freie_leitung_startet_weitere_downloads() {
    for auto_parallel in [true, false] {
        let mut cfg = Config::new(20 * MB);
        cfg.throttle_bps = Some(MB);
        let srv = spawn(cfg).await;
        let dir = tempfile::tempdir().unwrap();
        let s = Settings { connections: 1, auto_parallel, ..settings(dir.path(), 2) };
        let m = Manager::open(&dir.path().join("velo.db"), s).unwrap();
        for _ in 0..5 {
            m.add(&srv.url("/file"), start()).await.unwrap();
        }
        let mut most = 0;
        for _ in 0..240 {
            most = most.max(m.tick(false).len());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(most > 2, auto_parallel, "{most} gleichzeitig");
    }
}

/// Nur die zusaetzlichen Downloads stossen ans Limit des Servers: warten statt Fehler.
#[tokio::test(flavor = "multi_thread")]
async fn server_lehnt_zusaetzliche_downloads_ab_ohne_fehler() {
    let mut cfg = Config::new(14 * MB);
    cfg.throttle_bps = Some(MB);
    cfg.max_conns = Some(2);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), Settings { connections: 1, ..settings(dir.path(), 2) }).unwrap();
    let mut ids = Vec::new();
    for _ in 0..2 {
        ids.push(m.add(&srv.url("/file"), start()).await.unwrap().id);
    }
    // Mit Termin eintragen: sonst fragt Velo sofort beim vollen Server an
    let soon = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64 + 3;
    let late = m.add(&srv.url("/file"), AddOptions { scheduled_at: Some(soon), ..start() }).await.unwrap().id;
    let mut asked = false;
    for _ in 0..260 {
        m.tick(false);
        let row = m.get(late).unwrap();
        assert_ne!(row.state, State::Failed, "{:?}", row.error);
        asked |= row.state == State::Queued && row.retry_at.is_some();
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(asked, "dritter Download wurde nie versucht");
    for id in ids {
        assert_ne!(m.get(id).unwrap().state, State::Failed);
    }
}

/// Nimmt Verbindungen an und antwortet nie (ueberlasteter Hoster).
async fn silent_server() -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = l.accept().await {
            held.push(s);
        }
    });
    format!("http://{addr}/haengt.bin")
}

fn in_one_second() -> Option<i64> {
    Some(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64 + 1)
}

/// Ein Server, der nicht antwortet, darf weder andere Starts noch Pause oder Entfernen aufhalten.
#[tokio::test(flavor = "multi_thread")]
async fn haengender_server_blockiert_weder_andere_downloads_noch_pause() {
    let mut cfg = Config::new(40 * MB);
    cfg.throttle_bps = Some(MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 4)).unwrap();
    let _loop = m.spawn_loop(|_| {});
    let silent = silent_server().await;
    let runs = m.add(&srv.url("/file"), start()).await.unwrap().id;
    let a = m.add(&silent, AddOptions { scheduled_at: in_one_second(), ..start() }).await.unwrap().id;
    let b = m.add(&silent, AddOptions { scheduled_at: in_one_second(), ..start() }).await.unwrap().id;
    let late = m.add(&srv.url("/file"), AddOptions { scheduled_at: in_one_second(), ..start() }).await.unwrap().id;

    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(m.get(late).unwrap().state, State::Running, "haengender Server blockiert andere Starts");
    let fast = Duration::from_secs(2);
    tokio::time::timeout(fast, m.pause(runs)).await.expect("Pause haengt").unwrap();
    assert_eq!(m.get(runs).unwrap().state, State::Paused);
    tokio::time::timeout(fast, m.pause(a)).await.expect("Pause beim Starten haengt").unwrap();
    tokio::time::timeout(fast, m.remove(b, true)).await.expect("Entfernen haengt").unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(m.get(a).unwrap().state, State::Paused, "startet trotz Pause");
    assert!(m.get(b).is_err());
}

/// Regler nach unten: Ueberzaehlige halten an und warten, der Rest laedt weiter.
#[tokio::test(flavor = "multi_thread")]
async fn weniger_gleichzeitige_downloads_wirken_sofort() {
    let mut cfg = Config::new(40 * MB);
    cfg.throttle_bps = Some(MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 4)).unwrap();
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(m.add(&srv.url("/file"), start()).await.unwrap().id);
    }
    m.fill_slots().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    m.set_settings(settings(dir.path(), 2)).await.unwrap();
    let states: Vec<State> = ids.iter().map(|&i| m.get(i).unwrap().state).collect();
    assert_eq!(states, [State::Running, State::Running, State::Queued, State::Queued], "die aeltesten laufen weiter");
    assert!(m.get(ids[3]).unwrap().done > 0, "Stand verloren");
}

/// Alle Plaetze belegt: Was der Nutzer startet, laeuft sofort. Der zuletzt gestartete macht Platz.
#[tokio::test(flavor = "multi_thread")]
async fn start_von_hand_ersetzt_den_zuletzt_gestarteten() {
    let mut cfg = Config::new(40 * MB);
    cfg.throttle_bps = Some(MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    let mut id = Vec::new();
    for _ in 0..5 {
        id.push(m.add(&srv.url("/file"), start()).await.unwrap().id);
        m.fill_slots().await;
    }
    let running = || -> Vec<usize> {
        (0..id.len()).filter(|&i| m.get(id[i]).unwrap().state == State::Running).collect()
    };
    assert_eq!(running(), [0, 1]);
    for (click, expected) in [(4, [0, 4]), (3, [0, 3]), (4, [0, 4])] {
        tokio::time::timeout(Duration::from_secs(2), m.resume(id[click])).await.unwrap().unwrap();
        m.fill_slots().await;
        assert_eq!(running(), expected, "nach Start von {click}");
    }
    assert_eq!(m.get(id[1]).unwrap().state, State::Queued, "verdraengte warten, statt pausiert zu sein");
}

/// Gleiche Datei nochmal: fertig -> nichts tun, angefangen -> fortsetzen, auch mit neuer Adresse.
#[tokio::test(flavor = "multi_thread")]
async fn schon_geladenes_wird_uebersprungen_und_angefangenes_fortgesetzt() {
    use velo_core::Added;
    let size = 8 * MB;
    let mut cfg = Config::new(size);
    cfg.throttle_bps = Some(2 * MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    let again = |query: &str| {
        let (m, url) = (m.clone(), srv.url(&format!("/file?{query}")));
        async move { m.add_or_reuse(&url, start()).await.unwrap() }
    };
    let (it, how) = again("a").await;
    assert_eq!(how, Added::New);
    wait_until(&m, it.id, |_, done| done > size / 4).await;
    assert_eq!(again("a").await.1, Added::Already, "laeuft schon");
    m.pause(it.id).await.unwrap();
    // Hoster geben jedes Mal eine neue Adresse heraus
    let (same, how) = again("b").await;
    assert_eq!((same.id, how), (it.id, Added::Resumed));
    assert!(same.url.ends_with("?b"), "alte Adresse waere abgelaufen");
    wait_until(&m, it.id, |s, _| s == State::Done).await;
    assert_eq!(sha256_file(std::path::Path::new(&it.path)), expected_sha256(size));
    let (same, how) = again("c").await;
    assert_eq!((same.id, how), (it.id, Added::Already));

    // Auch nach "Liste leeren" bekannt, aber nicht, wenn die Datei geloescht wurde
    assert_eq!(m.clear(false, false).await.unwrap(), 1);
    let (done, how) = again("d").await;
    assert_eq!((done.state, how), (State::Done, Added::Already));
    std::fs::remove_file(&it.path).unwrap();
    assert_eq!(again("e").await.1, Added::New);
    assert_eq!(m.list().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn liste_leeren_und_alle_pausieren_oder_fortsetzen() {
    let mut cfg = Config::new(20 * MB);
    cfg.throttle_bps = Some(MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    let mut paths = Vec::new();
    for _ in 0..4 {
        paths.push(m.add(&srv.url("/file"), start()).await.unwrap().path);
    }
    m.fill_slots().await;
    let count = |state| m.list().unwrap().iter().filter(|i| i.state == state).count();
    m.pause_all().await.unwrap();
    assert_eq!(count(State::Paused), 4);
    m.resume_all().await.unwrap();
    m.fill_slots().await;
    assert_eq!((count(State::Running), count(State::Queued)), (2, 2));
    assert_eq!(m.clear(false, false).await.unwrap(), 0, "nichts fertig");
    assert_eq!(m.clear(true, true).await.unwrap(), 4);
    assert!(m.list().unwrap().is_empty());
    assert!(paths.iter().all(|p| !std::path::Path::new(p).exists()), "angefangene Dateien liegen noch da");
}

/// Alltag des Nutzers: acht grosse Dateien mit je acht Verbindungen. Bedienung muss sofort gehen.
#[tokio::test(flavor = "multi_thread")]
async fn acht_grosse_downloads_bleiben_bedienbar() {
    let mut cfg = Config::new(1024 * MB);
    cfg.throttle_bps = Some(MB / 4);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 8)).unwrap();
    let _loop = m.spawn_loop(|_| {});
    let mut ids = Vec::new();
    for _ in 0..8 {
        ids.push(m.add(&srv.url("/file"), start()).await.unwrap().id);
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(ids.iter().all(|&i| m.get(i).unwrap().state == State::Running));
    let mut slowest = Duration::ZERO;
    for (n, &id) in ids.iter().enumerate() {
        let t = std::time::Instant::now();
        if n % 2 == 0 { m.pause(id).await.unwrap() } else { m.remove(id, true).await.unwrap() }
        slowest = slowest.max(t.elapsed());
    }
    println!("langsamste Aktion: {slowest:?}");
    assert!(slowest < Duration::from_secs(2), "{slowest:?}");
}

/// VPN faellt genau zwischen zwei Pruefungen weg: auch dann darf nichts mehr rausgehen.
#[tokio::test(flavor = "multi_thread")]
async fn kill_switch_wirkt_sofort_ohne_auf_die_naechste_pruefung_zu_warten() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let mut s = settings(dir.path(), 2);
    s.interface = Some("vpn0".into());
    let m = Manager::open(&dir.path().join("velo.db"), s).unwrap();
    let up = Arc::new(AtomicBool::new(true));
    let u = up.clone();
    m.set_resolver(move |_| u.load(Ordering::SeqCst).then(|| "127.0.0.1".parse().unwrap()));
    assert!(!m.check_network().await.blocked);
    assert!(m.net_guard().is_ok());

    up.store(false, Ordering::SeqCst);
    assert!(m.net_guard().is_err(), "Sperre greift erst mit der naechsten Pruefung");
    assert!(m.add(&srv.url("/file"), start()).await.is_err());
    m.check_link(&srv.url("/file")).await;
    assert_eq!(srv.stats.requests.load(Ordering::SeqCst), 0, "Anfrage trotz fehlendem VPN");
}

/// Nimmt Verbindungen an und antwortet nie. Zaehlt sie.
async fn stummer_server() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/a.zip", l.local_addr().unwrap());
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let n = count.clone();
    tokio::spawn(async move {
        let mut open = Vec::new();
        loop {
            open.push(l.accept().await.unwrap());
            n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    (url, count)
}

/// Fehlt das VPN schon beim Start, ist auch der Client selbst gesperrt: Ein vergessener
/// `net_guard` darf nicht ungebunden hinaus.
#[tokio::test(flavor = "multi_thread")]
async fn fehlende_schnittstelle_sperrt_auch_den_client() {
    use std::sync::atomic::Ordering;
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let mut s = settings(dir.path(), 2);
    s.interface = Some("Velo-Test-gibt-es-nicht".into());
    let m = Manager::open(&dir.path().join("velo.db"), s).unwrap();
    assert!(m.engine().probe(&srv.url("/file"), &Default::default()).await.is_err());
    // VPN da, dann wieder weg
    m.set_resolver(|_| Some("127.0.0.1".parse().unwrap()));
    assert!(!m.check_network().await.blocked);
    assert!(m.engine().probe(&srv.url("/file"), &Default::default()).await.is_ok());
    let before = srv.stats.requests.load(Ordering::SeqCst);
    m.set_resolver(|_| None);
    assert!(m.check_network().await.blocked);
    assert!(m.engine().probe(&srv.url("/file"), &Default::default()).await.is_err());
    assert_eq!(srv.stats.requests.load(Ordering::SeqCst), before, "Anfrage trotz Sperre");
}

/// Neue Adresse nach einem Serverwechsel des VPN: Bis Velo neu gebunden hat, geht nichts hinaus.
#[tokio::test(flavor = "multi_thread")]
async fn frei_ist_erst_was_auch_gebunden_ist() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = settings(dir.path(), 2);
    s.interface = Some("vpn0".into());
    let m = Manager::open(&dir.path().join("velo.db"), s).unwrap();
    m.set_resolver(|_| Some("127.0.0.1".parse().unwrap()));
    m.check_network().await;
    assert!(m.net_guard().is_ok());
    m.set_resolver(|_| Some("127.0.0.2".parse().unwrap()));
    assert!(m.net_guard().is_err(), "noch an die alte Adresse gebunden");
    m.check_network().await;
    assert!(m.net_guard().is_ok());
}

/// Wer waehrend einer Abfrage ein VPN waehlt, will nicht, dass sie ungebunden zu Ende laeuft.
#[tokio::test(flavor = "multi_thread")]
async fn neu_gewaehlte_schnittstelle_beendet_laufende_abfragen() {
    use std::sync::atomic::Ordering;
    let (url, count) = stummer_server().await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    m.set_resolver(|_| None);
    let (a, b) = (m.clone(), m.clone());
    let (u1, u2) = (url.clone(), url.clone());
    let check = tokio::spawn(async move { a.check_link(&u1).await });
    let add = tokio::spawn(async move { b.add(&u2, start()).await });
    while count.load(Ordering::SeqCst) < 2 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let mut s = m.settings();
    s.interface = Some("vpn0".into());
    m.set_settings(s).await.unwrap();
    let limit = Duration::from_secs(5);
    let c = tokio::time::timeout(limit, check).await.expect("Pruefung laeuft weiter").unwrap();
    assert_eq!(c.status, velo_core::LinkStatus::Offline);
    assert!(c.message.unwrap().contains("vpn0"));
    let e = tokio::time::timeout(limit, add).await.expect("Hinzufuegen laeuft weiter").unwrap().unwrap_err();
    assert!(matches!(e, velo_core::Error::Network(_)), "{e}");
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

/// Ist das neu gewaehlte VPN verbunden, beginnt die Abfrage darueber von vorn.
#[tokio::test(flavor = "multi_thread")]
async fn abfrage_beginnt_auf_der_neuen_leitung_von_vorn() {
    use std::sync::atomic::Ordering;
    let (url, count) = stummer_server().await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    m.set_resolver(|_| Some("127.0.0.1".parse().unwrap()));
    let a = m.clone();
    let check = tokio::spawn(async move { a.check_link(&url).await });
    let reached = async |n| {
        for _ in 0..500 {
            if count.load(Ordering::SeqCst) == n {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    };
    assert!(reached(1).await);
    let mut s = m.settings();
    s.interface = Some("vpn0".into());
    m.set_settings(s).await.unwrap();
    assert!(reached(2).await, "keine neue Abfrage");
    check.abort();
}

/// Updates und alles andere neben den Downloads
#[tokio::test(flavor = "multi_thread")]
async fn zugang_gilt_nur_fuer_die_gewaehlte_schnittstelle() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let mut s = settings(dir.path(), 2);
    s.interface = Some("vpn0".into());
    let m = Manager::open(&dir.path().join("velo.db"), s).unwrap();
    m.set_resolver(|_| None);
    m.check_network().await;
    assert!(matches!(m.access(), Err(velo_core::Error::Network(_))));

    m.set_resolver(|_| Some("127.0.0.1".parse().unwrap()));
    m.check_network().await;
    let net = m.access().unwrap();
    assert!(net.bound());
    let ask = net.client().get(srv.url("/file")).send();
    assert!(net.run(ask).await.unwrap().unwrap().status().is_success());

    // VPN faellt unterwegs weg
    let m2 = m.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        m2.set_resolver(|_| None);
        m2.check_network().await;
    });
    let end = tokio::time::timeout(Duration::from_secs(5), net.run(std::future::pending::<()>())).await;
    assert!(end.expect("laeuft ohne VPN weiter").is_err());
    // Der alte Zugang gilt nicht wieder, wenn eine andere Leitung da ist
    m.set_resolver(|_| Some("127.0.0.2".parse().unwrap()));
    m.check_network().await;
    assert!(net.run(async {}).await.is_err());
    assert!(m.access().unwrap().run(async {}).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn einstellungen_bleiben_nach_neustart() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velo.db");
    {
        let m = Manager::open(&db, settings(dir.path(), 4)).unwrap();
        let mut s = m.settings();
        s.max_parallel = 7;
        s.connections = 12;
        s.interface = Some("Velo-Test-gibt-es-nicht".into());
        m.set_settings(s).await.unwrap();
    }
    let m = Manager::open(&db, settings(dir.path(), 4)).unwrap();
    let s = m.settings();
    assert_eq!((s.max_parallel, s.connections, s.interface.as_deref()), (7, 12, Some("Velo-Test-gibt-es-nicht")));
    // Schnittstelle existiert hier nicht: gesperrt statt ungebunden
    assert!(m.check_network().await.blocked);
}

#[tokio::test(flavor = "multi_thread")]
async fn online_pruefung_erkennt_datei_seite_und_fehler() {
    use velo_core::LinkStatus;
    use velo_links::Kind;

    let size = 3 * MB;
    let srv = spawn(Config::new(size)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();

    // ohne Endung in der Adresse, aber der Server liefert eine Datei
    let c = m.check_link(&srv.url("/file")).await;
    assert_eq!(c.status, LinkStatus::Online, "{c:?}");
    assert_eq!(c.kind, Kind::Direct);
    assert_eq!(c.size, Some(size));
    assert_eq!(c.filename.as_deref(), Some("file"));
    assert!(c.resumable);

    // Webseite bleibt Webseite
    let c = m.check_link(&srv.url("/page.html")).await;
    assert_eq!(c.status, LinkStatus::Online);
    assert_eq!(c.kind, Kind::Page);

    // .rar-Adresse, aber HTML kommt zurueck: keine Datei
    let c = m.check_link(&srv.url("/fake.rar")).await;
    assert_eq!(c.kind, Kind::Page, "{c:?}");

    // gibt es nicht
    let c = m.check_link(&srv.url("/gibtsnicht.zip")).await;
    assert_eq!(c.status, LinkStatus::Offline);
    assert!(c.message.as_deref().unwrap_or("").contains("404"), "{c:?}");

    // Stream/Magnet: noch kein Modul, aber erkannt (kein Netzwerkzugriff)
    let c = m.check_link("https://cdn.example.com/live/master.m3u8").await;
    assert_eq!((c.kind, c.status), (Kind::Video, LinkStatus::Unsupported));
    let c = m.check_link("magnet:?xt=urn:btih:abc").await;
    assert_eq!((c.kind, c.status), (Kind::Magnet, LinkStatus::Unsupported));
}

#[tokio::test(flavor = "multi_thread")]
async fn eigener_name_und_ordner_werden_angezeigt() {
    let srv = spawn(Config::new(MB)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    let sub = dir.path().join("Paket");
    let opts = AddOptions { start: true, filename: Some("Mein Name.bin".into()), dir: Some(sub.clone()), ..Default::default() };
    let it = m.add(&srv.url("/file"), opts.clone()).await.unwrap();
    assert_eq!(it.filename, "Mein Name.bin");
    assert_eq!(it.path, sub.join("Mein Name.bin"));
    // gleicher Name nochmal: Datei bekommt " (1)", die Liste muss das auch zeigen
    let it2 = m.add(&srv.url("/file"), opts).await.unwrap();
    assert_eq!(it2.filename, "Mein Name (1).bin");
    wait_until(&m, it2.id, |s, _| s == State::Done).await;
    assert!(sub.join("Mein Name (1).bin").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn browser_cookies_gehen_mit_auch_nach_neustart() {
    let size = 4 * MB;
    let mut cfg = Config::new(size);
    cfg.require_cookie = Some("sid=geheim".into());
    cfg.throttle_bps = Some(2 * MB);
    let srv = spawn(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velo.db");
    let headers = vec![("Cookie".to_string(), "sid=geheim".to_string())];

    // ohne Cookie: abgelehnt
    {
        let m = Manager::open(&db, settings(dir.path(), 2)).unwrap();
        assert!(m.add(&srv.url("/file"), start()).await.is_err(), "ohne Cookie haette 403 kommen muessen");
    }
    // mit Cookie: starten, mittendrin "App schliessen", neu oeffnen, fertig laden
    let id = {
        let m = Manager::open(&db, settings(dir.path(), 2)).unwrap();
        let it = m.add(&srv.url("/file"), AddOptions { headers: headers.clone(), ..start() }).await.unwrap();
        wait_until(&m, it.id, |_, done| done > size / 4).await;
        m.pause(it.id).await.unwrap();
        it.id
    };
    let m = Manager::open(&db, settings(dir.path(), 2)).unwrap();
    m.resume(id).await.unwrap();
    wait_until(&m, id, |s, _| s == State::Done).await;
    let it = m.get(id).unwrap();
    assert_eq!(sha256_file(std::path::Path::new(&it.path)), expected_sha256(size));
}

#[tokio::test(flavor = "multi_thread")]
async fn filehoster_link_und_abgelaufener_direktlink() {
    use velo_core::LinkStatus;
    use velo_links::Kind;
    use velo_testserver::{Page, spawn_pages};

    let size = 4 * MB;
    let mut cfg = Config::new(size);
    // Langsam genug, dass die Pause auch auf einem ausgelasteten PC vor dem Ende kommt
    cfg.throttle_bps = Some(MB / 4);
    let file = spawn(cfg).await;
    let page = |target: &str| {
        vec![Page::html(
            "/file/k/x.bin/file",
            &format!(r#"<div class="filename">Mein Film.bin</div><a class="input" id="downloadButton" href="{target}">Download</a>"#),
        )]
    };
    let mf = spawn_pages(page(&file.url("/file"))).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    m.override_hoster("https://www.mediafire.com", &mf.url(""));
    let link = "https://www.mediafire.com/file/k/x.bin/file";

    let c = m.check_link(link).await;
    assert_eq!((c.status, c.kind), (LinkStatus::Online, Kind::Hoster), "{c:?}");
    assert_eq!(c.size, Some(size));
    assert_eq!(c.filename.as_deref(), Some("Mein Film.bin"));

    let it = m.add(link, start()).await.unwrap();
    assert_eq!(it.filename, "Mein Film.bin");
    wait_until(&m, it.id, |_, done| done > size / 4).await;
    m.pause(it.id).await.unwrap();
    assert_eq!(m.get(it.id).unwrap().state, State::Paused);

    // Direktlink laeuft ab: alter Server weg, Hoster-Seite zeigt auf einen neuen
    drop(file);
    let file2 = spawn(Config::new(size)).await;
    mf.set(page(&file2.url("/file")));
    m.resume(it.id).await.unwrap();
    wait_until(&m, it.id, |s, _| s == State::Done).await;
    let done = m.get(it.id).unwrap();
    assert_eq!(sha256_file(std::path::Path::new(&done.path)), expected_sha256(size));
    assert!(file2.stats.requests.load(std::sync::atomic::Ordering::SeqCst) > 0, "neuer Link nicht benutzt");
}

#[tokio::test(flavor = "multi_thread")]
async fn hoster_liste_wird_aufgeklappt() {
    use velo_core::LinkStatus;
    use velo_testserver::{Page, spawn_pages};

    let pd = spawn_pages(vec![Page::json(
        "/api/list/L1",
        r#"{"title":"Paket","files":[{"id":"f1","name":"a.part1.rar","size":10},{"id":"f2","name":"a.part2.rar","size":20}]}"#,
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    m.override_hoster("https://pixeldrain.com", &pd.url(""));
    let c = m.check_link("https://pixeldrain.com/l/L1").await;
    assert_eq!(c.status, LinkStatus::Online, "{c:?}");
    assert_eq!(c.children.len(), 2);
    assert_eq!(c.children[1].filename.as_deref(), Some("a.part2.rar"));
    assert_eq!(c.size, Some(30));
    // direkt hinzufuegen geht nicht, das macht der LinkGrabber pro Datei
    assert!(m.add("https://pixeldrain.com/l/L1", start()).await.is_err());
}

/// Datei steht nur im Cookie der Weiterleitung: ohne Cookie antwortet das Ziel mit 404.
#[tokio::test]
async fn weiterleitung_mit_cookie_ist_nicht_offline() {
    use velo_core::{Error, LinkStatus};
    use velo_testserver::{Page, spawn_pages};

    let srv = spawn_pages(vec![
        Page::redirect("/abc/Film.part01.rar", "/download").header("Set-Cookie", "file=abc; path=/"),
        Page::html(
            "/download",
            r#"<form method="post" id="downloadForm"><input type="hidden" name="op" value="download1">
            <input type="hidden" name="fname" value="Film.part01.rar"><div class="cf-turnstile" data-sitekey="x"></div>
            <button id="method_free" disabled>Free download</button></form>"#,
        )
        .needs_cookie("file=abc"),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    let c = m.check_link(&srv.url("/abc/Film.part01.rar")).await;
    assert_eq!(c.status, LinkStatus::Captcha, "{c:?}");
    assert_eq!(c.filename.as_deref(), Some("Film.part01.rar"));
    let r = m.add(&srv.url("/abc/Film.part01.rar"), start()).await;
    assert!(matches!(r, Err(Error::Browser { captcha: true })), "{r:?}");
    // wirklich geloeschte Dateien bleiben offline
    assert_eq!(m.check_link(&srv.url("/weg.rar")).await.status, LinkStatus::Offline);
}

#[tokio::test]
async fn limit_eines_beliebigen_servers_ist_nicht_offline() {
    use velo_core::LinkStatus;
    use velo_testserver::{Page, spawn_pages};

    let srv = spawn_pages(vec![Page::html("/a.rar", "Rate limited by storage provider").status(429)]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    let c = m.check_link(&srv.url("/a.rar")).await;
    assert_eq!(c.status, LinkStatus::Limited, "{c:?}");
}

#[tokio::test]
async fn hoster_limit_ist_im_linkgrabber_nicht_offline() {
    use velo_core::LinkStatus;
    use velo_testserver::{Page, spawn_pages};

    let pd = spawn_pages(vec![
        Page::json("/api/file/limit/info", "{}").status(429).header("Retry-After", "90"),
    ]).await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    m.override_hoster("https://pixeldrain.com", &pd.url(""));
    let url = "https://pixeldrain.com/u/limit";

    let check = m.check_link(url).await;
    assert_eq!(check.status, LinkStatus::Limited);
    assert!(check.message.unwrap().contains("90 s"));
    let item = m.add(url, start()).await.unwrap();
    assert_eq!(item.state, State::Queued);
    assert!(item.retry_at.is_some());
}

#[tokio::test]
async fn hoster_wartezeit_ueberlebt_neustart_und_belegt_keinen_slot() {
    use velo_testserver::{Page, spawn_pages};

    let pd = spawn_pages(vec![
        Page::json("/api/file/limit/info", "{}").status(429).header("Retry-After", "3"),
    ]).await;
    let file = spawn(Config::new(8192)).await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velo.db");
    let prefs = settings(dir.path(), 1);
    let m = Manager::open(&db, prefs.clone()).unwrap();
    m.override_hoster("https://pixeldrain.com", &pd.url(""));
    let url = "https://pixeldrain.com/u/limit";
    let check = m.check_link(url).await;
    let item = m.add(url, AddOptions { retry_at: check.retry_at, ..start() }).await.unwrap();
    let retry_at = item.retry_at.expect("Wartezeit wird gespeichert");
    assert_eq!(item.state, State::Queued);
    let other = m.add(&file.url("/file"), start()).await.unwrap();
    wait_until(&m, other.id, |s, _| s == State::Done).await;
    assert_eq!(m.get(item.id).unwrap().state, State::Queued);
    assert_eq!(pd.srv.stats.requests.load(std::sync::atomic::Ordering::Relaxed), 1);
    drop(m);

    let m = Manager::open(&db, prefs).unwrap();
    m.override_hoster("https://pixeldrain.com", &pd.url(""));
    assert_eq!(m.get(item.id).unwrap().retry_at, Some(retry_at));
    let loop_handle = m.spawn_loop(|_| {});
    for _ in 0..200 {
        if m.get(item.id).unwrap().retry_at.is_some_and(|at| at > retry_at) { break }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let extended = m.get(item.id).unwrap();
    assert_eq!(extended.state, State::Queued);
    assert!(extended.retry_at.unwrap() > retry_at);
    let body = vec![b'x'; 8192];
    let mut download = Page::html("/api/file/limit?download", "");
    download.content_type = "application/octet-stream".into();
    download.body = body.clone();
    pd.set(vec![Page::json("/api/file/limit/info", r#"{"name":"fertig.bin","size":8192}"#), download]);
    for _ in 0..200 {
        if m.get(item.id).unwrap().state == State::Done { break }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    loop_handle.abort();
    let done = m.get(item.id).unwrap();
    assert_eq!(done.state, State::Done, "{done:?}");
    assert_eq!(done.retry_at, None);
    assert_eq!(done.filename, "fertig.bin");
    assert_eq!(std::fs::read(done.path).unwrap(), body);
}

#[tokio::test]
async fn pixeldrain_konto_wird_nur_am_eigenen_server_verwendet() {
    use std::sync::atomic::Ordering;
    use velo_core::LinkStatus;
    use velo_testserver::{Page, spawn_pages};

    let mut download = Page::html("/payload", "Velo-Inhalt");
    download.content_type = "application/octet-stream".into();
    let external = spawn_pages(vec![download]).await;
    let pd = spawn_pages(vec![
        Page::json("/api/file/abc/info", r#"{"name":"test.bin","size":11}"#),
        Page::html("/api/file/abc?download", "").status(302)
            .header("Location", &external.url("/payload")),
    ]).await;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velo.db");
    let manager = Manager::open(&db, settings(dir.path(), 2)).unwrap();
    manager.override_hoster("https://pixeldrain.com", &pd.url(""));
    manager.set_pixeldrain_key(Some("velo-test-key")).unwrap();
    let link = "https://pixeldrain.com/u/abc";

    let check = manager.check_link(link).await;
    assert_eq!(check.status, LinkStatus::Online);
    let item = manager.add(link, start()).await.unwrap();
    wait_until(&manager, item.id, |state, _| state == State::Done).await;
    assert_eq!(std::fs::read(&item.path).unwrap(), b"Velo-Inhalt");
    assert!(pd.srv.stats.authorized_requests.load(Ordering::Relaxed) >= 6);
    assert_eq!(external.srv.stats.authorized_requests.load(Ordering::Relaxed), 0);
    assert!(!serde_json::to_string(&check).unwrap().contains("velo-test-key"));
    assert!(velo_store::Store::open(&db).unwrap().get(item.id).unwrap().headers.is_empty());

    manager.set_pixeldrain_key(None).unwrap();
    let previous = pd.srv.stats.authorized_requests.load(Ordering::Relaxed);
    assert_eq!(manager.check_link(link).await.status, LinkStatus::Online);
    assert_eq!(pd.srv.stats.authorized_requests.load(Ordering::Relaxed), previous);
}

#[tokio::test]
async fn captcha_braucht_eine_manuelle_bestaetigung_im_browser() {
    use velo_core::LinkStatus;
    use velo_testserver::{Page, spawn_pages};

    let srv = spawn_pages(vec![
        Page::html("/file/abc/test.zip", "<form><div class='g-recaptcha' data-sitekey='test'></div></form>"),
        Page::html("/download?id=ABC&export=download&confirm=t", "<div class='cf-turnstile'></div>").status(403),
    ]).await;
    let dir = tempfile::tempdir().unwrap();
    let manager = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    manager.override_hoster("https://www.mediafire.com", &srv.url(""));
    manager.override_hoster("https://drive.usercontent.google.com", &srv.url(""));

    for url in [
        "https://www.mediafire.com/file/abc/test.zip",
        "https://drive.google.com/file/d/ABC/view",
    ] {
        let c = manager.check_link(url).await;
        assert_eq!(c.status, LinkStatus::Captcha, "{c:?}");
        assert_eq!(c.url, url);
        assert!(manager.add(url, start()).await.unwrap_err().to_string().contains("Captcha"));
    }
    assert!(manager.list().unwrap().is_empty());
}

/// Hoster, den Velo nicht kennt: Cookie, Zwischenseite, Formular. Datei kommt vom Datei-Server.
#[tokio::test(flavor = "multi_thread")]
async fn unbekannter_hoster_wird_von_der_pruefung_bis_zur_datei_geladen() {
    use velo_core::LinkStatus;
    use velo_links::Kind;
    use velo_testserver::{Page, spawn_pages};

    let size = 3 * MB;
    let file = spawn(Config::new(size)).await;
    let site = spawn_pages(vec![
        Page::html("/x7/Urlaub.bin", &format!(r#"<h1>Urlaub.bin</h1><a href="{}">Download starten</a>"#, file.url("/file")))
            .post(&["op=download2"])
            .needs_cookie("sid=1"),
        Page::html(
            "/x7/Urlaub.bin",
            r#"<h1>Urlaub.bin</h1> 3 MB <form method="post"><input type="hidden" name="op" value="download2"><button>Free Download</button></form>"#,
        )
        .header("Set-Cookie", "sid=1; path=/"),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    let link = site.url("/x7/Urlaub.bin");

    let c = m.check_link(&link).await;
    assert_eq!((c.status, c.kind, c.size), (LinkStatus::Online, Kind::Hoster, Some(size)), "{c:?}");
    let posts = || site.hits().iter().filter(|h| h.method == "POST").count();
    assert_eq!(posts(), 1);

    let it = m.add(&link, start()).await.unwrap();
    assert_eq!(it.url, link, "gespeichert wird die Seite, nicht der ablaufende Direktlink");
    wait_until(&m, it.id, |s, _| s == State::Done).await;
    let done = m.get(it.id).unwrap();
    assert_eq!(sha256_file(std::path::Path::new(&done.path)), expected_sha256(size));
    assert_eq!(posts(), 1, "Pruefen, Hinzufuegen und Starten duerfen nicht dreimal warten");
}

#[tokio::test]
async fn webseite_wird_nie_als_htm_datei_geladen() {
    use velo_core::{Error, LinkStatus};
    use velo_testserver::{Page, spawn_pages};

    let srv = spawn_pages(vec![
        Page::html("/d/1", r#"<h1>x.zip</h1> 5 MB <button id="b">Download</button>"#),
        Page::html("/d/2", r#"<h1>x.zip</h1><button>Download</button><div class="cf-turnstile"></div>"#),
        Page::html("/d/3", "<title>Hallo</title>"),
        Page::html("/doku.html", "<title>Hallo</title>"),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();

    let c = m.check_link(&srv.url("/d/1")).await;
    assert_eq!((c.status, c.filename.as_deref()), (LinkStatus::Browser, Some("x.zip")), "{c:?}");
    assert_eq!(m.check_link(&srv.url("/d/2")).await.status, LinkStatus::Captcha);
    for (p, captcha) in [("/d/1", false), ("/d/2", true), ("/d/3", false)] {
        let e = m.add(&srv.url(p), start()).await.unwrap_err();
        assert!(matches!(e, Error::Browser { captcha: c } if c == captcha), "{p}: {e:?}");
    }
    assert!(m.list().unwrap().is_empty());
    // ausdruecklich eine HTML-Datei
    assert_eq!(m.add(&srv.url("/doku.html"), start()).await.unwrap().filename, "doku.html");
}

#[tokio::test]
async fn funde_auf_einer_webseite_sind_nicht_vorausgewaehlt() {
    use velo_testserver::{Page, spawn_pages};

    let srv = spawn_pages(vec![
        Page::html("/l/", r#"<title>Index of /l</title><a href="a.zip">a.zip</a><a href="b.zip">b.zip</a>"#),
        Page::file("/l/a.zip", "a.zip", b"a"),
        Page::file("/l/b.zip", "b.zip", b"b"),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let m = Manager::open(&dir.path().join("velo.db"), settings(dir.path(), 2)).unwrap();
    let c = m.check_link(&srv.url("/l/")).await;
    assert_eq!(c.children.len(), 2, "{c:?}");
    assert!(c.optional);
}
