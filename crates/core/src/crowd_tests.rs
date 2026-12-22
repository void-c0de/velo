//! Belegte Server: Wer wartet, haelt weder andere Server noch gesunde Dateien auf.

use super::*;
use velo_testserver::{Config, Fault, Page, TestServer, spawn, spawn_pages};

const KB: u64 = 1024;
const MB: u64 = 1024 * KB;

fn open(dir: &Path) -> Manager {
    let s = Settings { max_parallel: 4, connections: 1, auto_parallel: false, ..Settings::new(dir.join("dl")) };
    Manager::open(&dir.join("velo.db"), s).unwrap()
}

fn named(name: &str) -> AddOptions {
    AddOptions { start: true, filename: Some(format!("{name}.bin")), ..Default::default() }
}

/// Wartende Eintraege, die noch nie beim Server waren
async fn waiting(m: &Manager, urls: impl IntoIterator<Item = String>) -> Vec<i64> {
    let at = unix_seconds() + 600;
    let mut ids = Vec::new();
    for (n, url) in urls.into_iter().enumerate() {
        ids.push(m.add(&url, AddOptions { scheduled_at: Some(at), ..named(&format!("w{n}")) }).await.unwrap().id);
    }
    let st = m.inner.store.lock().unwrap();
    ids.iter().for_each(|id| st.schedule(*id, None).unwrap());
    ids
}

async fn until(what: &str, limit: u64, pred: impl Fn() -> bool) -> Duration {
    let t = Instant::now();
    while !pred() {
        assert!(t.elapsed() < Duration::from_secs(limit), "nach {limit} s immer noch nicht: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    t.elapsed()
}

fn state(m: &Manager, id: i64) -> State {
    m.get(id).unwrap().state
}

fn started(m: &Manager, id: i64) -> bool {
    matches!(state(m, id), State::Running | State::Done)
}

fn requests(srv: &TestServer) -> usize {
    srv.stats.requests.load(std::sync::atomic::Ordering::SeqCst)
}

/// Zwei einzelne Dateien lehnt der Server ab, Platz hat er genug: Die naechsten laden trotzdem.
#[tokio::test(flavor = "multi_thread")]
async fn einzeln_abgelehnte_dateien_halten_gesunde_nicht_auf() {
    let slow = Config { max_per_file: Some(1), throttle_bps: Some(256 * KB), ..Config::new(24 << 20) };
    let srv = spawn(slow).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let task = m.spawn_loop(|_| {});
    let mut long = Vec::new();
    for n in ["a", "b"] {
        long.push(m.add(&srv.url(&format!("/file?{n}")), named(n)).await.unwrap().id);
    }
    until("beide laden", 20, || long.iter().all(|id| state(&m, *id) == State::Running) && srv.stats.starts.lock().unwrap().len() >= 2).await;
    let bad = waiting(&m, ["a", "b"].map(|n| srv.url(&format!("/file?{n}")))).await;
    m.launch(unix_seconds());
    until("beide abgelehnt", 20, || bad.iter().all(|id| m.get(*id).unwrap().error.is_some())).await;
    let good = waiting(&m, ["c", "d"].map(|n| srv.url(&format!("/file?{n}")))).await;
    let t = until("beide gesunden laden", 40, || good.iter().all(|id| started(&m, *id))).await;
    println!("{t:?}");
    assert!(t < Duration::from_secs(9), "{t:?}");
    task.abort();
    m.pause_all().await.unwrap();
}

/// Ein Server mit einem Platz und langer Schlange: Links von anderen Servern warten nicht auf ihn.
#[tokio::test(flavor = "multi_thread")]
async fn voller_server_haelt_andere_server_nicht_auf() {
    let full = Config { max_conns: Some(1), throttle_bps: Some(512 * KB), ..Config::new(1280 * KB) };
    let (srv, free) = (spawn(full).await, spawn(Config::new(64 * KB)).await);
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let queue = waiting(&m, (0..16).map(|n| srv.url(&format!("/file?{n}")))).await;
    let task = m.spawn_loop(|_| {});
    until("der erste laedt", 20, || queue.iter().any(|id| state(&m, *id) == State::Running)).await;
    let mut all = Vec::new();
    for n in 0..8 {
        tokio::time::sleep(Duration::from_millis(2100)).await;
        // Velo unterscheidet Server am Namen
        let url = free.url(&format!("/file?{n}")).replace("127.0.0.1", "localhost");
        let id = waiting(&m, [url]).await[0];
        all.push(until("der freie Server liefert", 60, || started(&m, id)).await);
    }
    let done = queue.iter().filter(|id| state(&m, **id) == State::Done).count();
    println!("{all:?}, vom vollen fertig: {done}");
    assert!(all.iter().all(|t| *t < Duration::from_secs(3)), "{all:?}");
    assert!(done >= 4, "die Schlange selbst steht: {done}");
    task.abort();
    m.pause_all().await.unwrap();
}

/// Der Server gibt einen Platz erst nach 1,5 s frei. Auch gleich zu Beginn abgelehnte Eintraege
/// warten dann auf Velos eigenen Download, nicht mit wachsendem Abstand auf den Server.
#[tokio::test(flavor = "multi_thread")]
async fn server_mit_nachlauf_arbeitet_die_schlange_zuegig_ab() {
    let slow = Config {
        max_conns: Some(1),
        release_delay: Some(Duration::from_millis(1500)),
        throttle_bps: Some(512 * KB),
        ..Config::new(1536 * KB)
    };
    let srv = spawn(slow).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let ids = waiting(&m, (0..5).map(|n| srv.url(&format!("/file?{n}")))).await;
    let task = m.spawn_loop(|_| {});
    let t = until("alle fertig", 120, || ids.iter().all(|id| state(&m, *id) == State::Done)).await;
    println!("{t:?}, {} Anfragen", requests(&srv));
    task.abort();
}

/// Die Links fuehren erst ueber eine Weiterleitung zum vollen Server.
#[tokio::test(flavor = "multi_thread")]
async fn voller_server_hinter_weiterleitungen_wird_auch_geschont() {
    let full = Config { max_conns: Some(1), throttle_bps: Some(256 * KB), ..Config::new(24 << 20) };
    let srv = spawn(full).await;
    let to = |n: usize| srv.url(&format!("/file?{n}")).replace("127.0.0.1", "localhost");
    let pages = (0..21).map(|n| Page::html(&format!("/n{n}"), "").status(302).header("location", &to(n))).collect();
    let links = spawn_pages(pages).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let a = m.add(&links.url("/n0"), named("a")).await.unwrap().id;
    m.fill_slots().await;
    until("A laedt", 20, || state(&m, a) == State::Running && !srv.stats.starts.lock().unwrap().is_empty()).await;
    let before = requests(&srv);
    waiting(&m, (1..21).map(|n| links.url(&format!("/n{n}")))).await;
    m.fill_slots().await;
    let asked = requests(&srv) - before;
    println!("{asked} Anfragen");
    assert!((1..=12).contains(&asked), "{asked} Anfragen");
    m.pause_all().await.unwrap();
}

/// Zwei Dateien lehnt der Server immer ab, sonst hat er Platz genug. Kleine gesunde Dateien von
/// dort laden bald wieder mehrere zugleich, erst recht, wenn die kaputten entfernt sind.
#[tokio::test(flavor = "multi_thread")]
async fn kaputte_dateien_bremsen_viele_kleine_nicht_auf_dauer() {
    let latency = Duration::from_millis(200);
    let srv = spawn(Config { latency, throttle_bps: Some(MB), ..Config::new(192 * KB) }).await;
    let broken = spawn(Config { latency, faults: vec![Fault::Status(503)], ..Config::new(KB) }).await;
    let good = |from: usize, n: usize| (from..from + n).map(|n| srv.url(&format!("/file?{n}"))).collect::<Vec<_>>();
    let mut times = Vec::new();
    for with_broken in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let m = open(dir.path());
        let first = waiting(&m, good(0, 2)).await;
        let bad = if with_broken { waiting(&m, ["a", "b"].map(|n| broken.url(&format!("/file?{n}")))).await } else { vec![] };
        let rest = waiting(&m, good(2, 78)).await;
        let task = m.spawn_loop(|_| {});
        let done = |ids: &[i64]| ids.iter().all(|id| state(&m, *id) == State::Done);
        times.push(until("alle gesunden fertig", 200, || done(&first) && done(&rest)).await);
        for id in bad {
            assert_eq!(state(&m, id), State::Queued);
            m.remove(id, true).await.unwrap();
        }
        let more = waiting(&m, good(80, 60)).await;
        times.push(until("alle weiteren fertig", 200, || done(&more)).await);
        task.abort();
    }
    println!("ohne kaputte {:?}, mit {:?}", &times[..2], &times[2..]);
    assert!(times[2] < times[0] * 2 + Duration::from_secs(12), "{times:?}");
    assert!(times[3] < times[1] * 2, "{times:?}");
}

/// Dieselbe Adresse leitet auf einen vollen und auf einen freien Server weiter: Was zum freien
/// fuehrt, wartet nicht auf den vollen.
#[tokio::test(flavor = "multi_thread")]
async fn gemeinsame_adresse_haelt_den_freien_server_nicht_auf() {
    let full = Config { max_conns: Some(1), throttle_bps: Some(256 * KB), ..Config::new(3072 * KB) };
    let (srv, free) = (spawn(full).await, spawn(Config::new(64 * KB)).await);
    let to = |n: usize| match n {
        0..10 => srv.url(&format!("/file?{n}")).replace("127.0.0.1", "localhost"),
        _ => free.url(&format!("/file?{n}")).replace("127.0.0.1", "localhost."),
    };
    let pages = (0..20).map(|n| Page::html(&format!("/n{n}"), "").status(302).header("location", &to(n))).collect();
    let links = spawn_pages(pages).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let ids = waiting(&m, (0..20).map(|n| links.url(&format!("/n{n}")))).await;
    let task = m.spawn_loop(|_| {});
    let first = until("der freie Server liefert", 200, || ids[10..].iter().any(|id| started(&m, *id))).await;
    let all = first + until("alle vom freien fertig", 200, || ids[10..].iter().all(|id| state(&m, *id) == State::Done)).await;
    println!("erster {first:?}, alle {all:?}");
    assert!(first < Duration::from_secs(20) && all < Duration::from_secs(45), "erster {first:?}, alle {all:?}");
    task.abort();
    m.pause_all().await.unwrap();
}

/// Der volle Server sagt einem Download zu und gibt ihm dann doch keine Verbindung. Bis der
/// aufgibt, vergehen gut 40 s: So lange wartet nicht alles hinter derselben Adresse.
#[tokio::test(flavor = "multi_thread")]
async fn zugesagter_download_ohne_verbindung_haelt_die_anderen_nicht_auf() {
    let mut faults = vec![Fault::Status(503); 1000];
    faults[0] = Fault::None;
    let (srv, free) = (spawn(Config { faults, ..Config::new(MB) }).await, spawn(Config::new(64 * KB)).await);
    let to = |n: usize| match n {
        0..10 => srv.url(&format!("/file?{n}")).replace("127.0.0.1", "localhost"),
        _ => free.url(&format!("/file?{n}")).replace("127.0.0.1", "localhost."),
    };
    let pages = (0..20).map(|n| Page::html(&format!("/n{n}"), "").status(302).header("location", &to(n))).collect();
    let links = spawn_pages(pages).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path());
    let ids = waiting(&m, (0..20).map(|n| links.url(&format!("/n{n}")))).await;
    let task = m.spawn_loop(|_| {});
    let t = until("der freie Server liefert", 200, || ids[10..].iter().any(|id| started(&m, *id))).await;
    println!("{t:?}");
    assert!(t < Duration::from_secs(20), "{t:?}");
    task.abort();
    m.pause_all().await.unwrap();
}
