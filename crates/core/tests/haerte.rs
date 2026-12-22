//! Hunderte Downloads unter wilder Bedienung, VPN-Wechsel unter Last, volle Platte.
//!
//! Langer Lauf: `cargo test -p velo-core --test haerte -- --ignored --nocapture`
//! Anderer Zufall: `VELO_SEED=123`, Dauer des langen Laufs: `VELO_SEKUNDEN=600`.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use velo_core::{AddOptions, Error, FileMode, Item, Manager, Settings, State};
use velo_engine::Step;
use velo_testserver::{Config, Fault, expected_sha256, sha256_file, spawn};

const KB: u64 = 1 << 10;
const MB: u64 = 1 << 20;

fn seed() -> u64 {
    let seed = std::env::var("VELO_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(20_261_220);
    println!("Startwert: VELO_SEED={seed}");
    seed
}

fn open(dir: &Path, parallel: usize) -> Manager {
    let s = Settings { max_parallel: parallel, connections: 3, auto_parallel: false, ..Settings::new(dir.join("dl")) };
    Manager::open(&dir.join("velo.db"), s).unwrap()
}

fn named(name: String) -> AddOptions {
    AddOptions { filename: Some(name), start: true, ..Default::default() }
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

// ---- Viele Downloads ----

/// Eine zufaellige Handlung des Nutzers.
async fn handeln(m: &Manager, rng: &mut fastrand::Rng, url: &str, neu: &AtomicUsize) -> Result<String, Error> {
    let all: Vec<i64> = m.list()?.iter().map(|i| i.id).collect();
    if all.is_empty() {
        return Ok("leer".into());
    }
    let id = all[rng.usize(0..all.len())];
    let some: Vec<i64> = (0..rng.usize(1..12)).map(|_| all[rng.usize(0..all.len())]).collect();
    let was = match rng.usize(0..100) {
        // Statt zu entfernen hinzufuegen, sonst waere ein langer Lauf bald mit leerer Liste unterwegs
        60..69 if all.len() < 400 => 90,
        was => was,
    };
    match was {
        0..15 => m.pause(id).await?,
        15..35 => m.resume(id).await?,
        35..45 => m.pause_items(&some).await?,
        45..60 => m.resume_items(&some).await?,
        60..64 => m.remove(id, true).await?,
        64..69 => {
            let mode = if rng.bool() { FileMode::Delete } else { FileMode::Keep };
            let r = m.remove_items(&some[..some.len().min(3)], mode).await?;
            assert!(r.failed.is_empty(), "{r:?}");
        }
        69..82 => m.reorder(&some, rng.bool().then_some(id))?,
        82..90 => m.redownload_items(&some[..some.len().min(3)]).await?,
        90..95 => {
            let n = neu.fetch_add(1, Ordering::SeqCst);
            m.add_or_reuse(&format!("{url}?{n}"), named(format!("d{n}.bin"))).await?;
        }
        95 => m.pause_all().await?,
        _ => m.resume_all().await?,
    }
    Ok(format!("{was} mit {id}"))
}

async fn wilde_bedienung(entries: usize, secs: u64) {
    static PANICS: AtomicUsize = AtomicUsize::new(0);
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        // Fehlschlaege anderer Tests laufen in deren eigenem Thread
        if std::thread::current().name().is_some_and(|n| n.starts_with("tokio")) {
            PANICS.fetch_add(1, Ordering::SeqCst);
        }
        old(p);
    }));
    let seed = seed();
    let size = 150 * KB + 7;
    // 429/503 und Abbrueche im Wechsel, so langsam, dass immer etwas laeuft
    let mut faults = vec![Fault::None; 12];
    faults.extend([Fault::Drop(40 * KB), Fault::Status(429), Fault::Length(-1000), Fault::None, Fault::Status(503)]);
    let cfg = Config { throttle_bps: Some(200 * KB), faults, ..Config::new(size) };
    let srv = spawn(Config { faults: vec![], ..cfg.clone() }).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 20);
    let url = srv.url("/file");
    for n in 0..entries {
        m.add(&format!("{url}?{n}"), AddOptions { start: false, ..named(format!("d{n}.bin")) }).await.unwrap();
    }
    srv.set(cfg.clone());
    m.resume_all().await.unwrap();
    let _loop = m.spawn_loop(|_| {});
    let end = Instant::now() + Duration::from_secs(secs);
    // Zaehlt staendig mit: Zwischen zwei Handlungen fiele ein kurzes Zuviel sonst selten auf
    let watch = std::thread::spawn({
        let m = m.clone();
        move || {
            let mut most = 0;
            while Instant::now() < end {
                most = most.max(m.list().unwrap().iter().filter(|i| i.state == State::Running).count());
                std::thread::sleep(Duration::from_millis(1));
            }
            most
        }
    });
    let neu = Arc::new(AtomicUsize::new(entries));
    // Mehrere Handlungen gleichzeitig, wie aus Fenster, Tray und Browser
    let hands: Vec<_> = (0..3)
        .map(|h| {
            let (m, url, neu) = (m.clone(), url.clone(), neu.clone());
            let mut rng = fastrand::Rng::with_seed(seed + h);
            tokio::spawn(async move {
                let mut n = 0;
                while Instant::now() < end {
                    let r = tokio::time::timeout(Duration::from_secs(30), handeln(&m, &mut rng, &url, &neu)).await;
                    match r.unwrap_or_else(|_| panic!("Startwert {seed}: Handlung {n} haengt")) {
                        Ok(_) => {}
                        // Eine andere Hand war schneller, oder der Server lehnt gerade ab
                        Err(Error::Store(velo_store::Error::NotFound(_))) => {}
                        Err(Error::Engine(e)) if e.is_throttle() => {}
                        Err(e) => panic!("Startwert {seed}: Handlung {n}: {e}"),
                    }
                    let running = m.list().unwrap().iter().filter(|i| i.state == State::Running).count();
                    assert!(running <= 20, "Startwert {seed}: {running} gleichzeitig");
                    n += 1;
                    tokio::time::sleep(Duration::from_millis(rng.u64(0..60))).await;
                }
                n
            })
        })
        .collect();
    let mut n = 0;
    for h in hands {
        n += h.await.unwrap();
    }
    let most = watch.join().unwrap();
    assert!(most <= 20, "Startwert {seed}: {most} gleichzeitig");
    let left = m.list().unwrap().len();
    println!("{n} Handlungen, hoechstens {most} gleichzeitig, noch {left} Eintraege");
    assert!(left >= 300, "Startwert {seed}: nur noch {left} Eintraege");

    // Jetzt in Ruhe zu Ende
    srv.set(Config::new(size));
    let t = Instant::now();
    loop {
        let l = m.list().unwrap();
        if l.iter().all(|i| i.state == State::Done) {
            break;
        }
        if l.iter().any(|i| matches!(i.state, State::Paused | State::Failed)) {
            m.resume_all().await.unwrap();
        }
        let offen: Vec<_> = l.iter().filter(|i| i.state != State::Done).take(5).collect();
        assert!(t.elapsed() < Duration::from_secs(180), "Startwert {seed}: {offen:#?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Liste und Platte passen zusammen
    let items = m.list().unwrap();
    let paths: HashSet<String> = items.iter().map(|i| i.path.to_lowercase()).collect();
    assert_eq!(paths.len(), items.len(), "Startwert {seed}: zwei Eintraege, eine Datei");
    let soll = expected_sha256(size);
    let mut there = HashSet::new();
    for e in std::fs::read_dir(dir.path().join("dl")).unwrap() {
        let p = e.unwrap().path();
        // Auch Dateien ohne Eintrag (Entfernen mit "behalten") sind vollstaendig
        assert_eq!(sha256_file(&p), soll, "Startwert {seed}: {}", p.display());
        there.insert(p.to_string_lossy().to_lowercase());
    }
    let fehlt: Vec<_> = paths.difference(&there).collect();
    assert!(fehlt.is_empty(), "Startwert {seed}: {fehlt:?}");
    assert!(items.iter().all(|i| i.done == size), "Startwert {seed}");
    assert_eq!(PANICS.load(Ordering::SeqCst), 0, "Startwert {seed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn fuenfhundert_downloads_unter_wilder_bedienung() {
    wilde_bedienung(500, 8).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "langer Lauf, Aufruf siehe oben"]
async fn fuenfhundert_downloads_lang() {
    wilde_bedienung(500, std::env::var("VELO_SEKUNDEN").ok().and_then(|s| s.parse().ok()).unwrap_or(180)).await;
}

/// Ein angehaltener Download belegt seinen Platz, bis sein Stand gesichert ist. Vorher rueckt
/// niemand nach, sonst laufen kurz mehr als erlaubt.
#[tokio::test(flavor = "multi_thread")]
async fn platz_wird_erst_nach_dem_anhalten_frei() {
    let srv = spawn(Config { throttle_bps: Some(200 * KB), ..Config::new(20 * MB) }).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 2);
    let mut ids = Vec::new();
    for n in 0..3 {
        ids.push(m.add(&srv.url(&format!("/file?{n}")), named(format!("p{n}.bin"))).await.unwrap().id);
    }
    for &id in &ids[..2] {
        until(&m, id, |i| i.state == State::Running).await;
    }
    until_loaded(&m, ids[0]).await;
    // Das Sichern beim Anhalten haengt, bis der Test es freigibt
    let (hold, asked) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
    let (h, a) = (hold.clone(), asked.clone());
    m.engine().set_fault(move |s| {
        if s == Step::Sync {
            // Ohne `block_in_place` staende mit diesem Thread auch die Uhr von tokio still
            tokio::task::block_in_place(|| {
                while h.load(Ordering::SeqCst) {
                    a.store(true, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(2));
                }
            });
        }
        Ok(())
    });
    let (other, id) = (m.clone(), ids[0]);
    let pause = tokio::spawn(async move { other.pause(id).await });
    let t = Instant::now();
    while !asked.load(Ordering::SeqCst) {
        assert!(t.elapsed() < Duration::from_secs(20), "Anhalten sichert nichts");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    // Wie die Schleife der App: sucht jede Sekunde nach freien Plaetzen
    let mut most = 0;
    let mut free = 0;
    for _ in 0..50 {
        m.check_network().await;
        most = most.max(m.list().unwrap().iter().filter(|i| i.state == State::Running).count());
        free = free.max(m.slots().0);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    hold.store(false, Ordering::SeqCst);
    pause.await.unwrap().unwrap();
    assert_eq!((most, free), (2, 0), "gleichzeitig, freie Plaetze");
    // Danach rueckt der Naechste nach
    until(&m, ids[2], |i| i.state == State::Running).await;
    assert_eq!(m.get(ids[0]).unwrap().state, State::Paused);
}

/// Wartet, bis der Download Daten hat.
async fn until_loaded(m: &Manager, id: i64) {
    let t = Instant::now();
    while !m.tick(false).iter().any(|t| t.id == id && t.done > 0) {
        assert!(t.elapsed() < Duration::from_secs(20), "laedt nichts");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// ---- VPN ----

/// "VPN" ist 127.0.0.2 oder .3, die normale Leitung 127.0.0.1. Der Server sieht, woher jede
/// Verbindung kommt.
async fn vpn_wechsel(secs: u64) {
    let seed = seed();
    let mut rng = fastrand::Rng::with_seed(seed);
    let size = 400 * KB;
    let srv = spawn(Config { throttle_bps: Some(400 * KB), ..Config::new(size) }).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 8);
    let on = Arc::new(AtomicU8::new(2));
    let ip = on.clone();
    m.set_resolver(move |_| match ip.load(Ordering::SeqCst) {
        0 => None,
        n => Some(IpAddr::from([127, 0, 0, n])),
    });
    m.set_settings(Settings { interface: Some("VPN".into()), ..m.settings() }).await.unwrap();
    let url = srv.url("/file");
    for n in 0..40 {
        m.add(&format!("{url}?{n}"), named(format!("v{n}.bin"))).await.unwrap();
    }
    let _loop = m.spawn_loop(|_| {});
    let end = Instant::now() + Duration::from_secs(secs);
    let (other, u) = (m.clone(), url.clone());
    let nebenher = tokio::spawn(async move {
        while Instant::now() < end {
            let _ = tokio::time::timeout(Duration::from_secs(1), other.check_link(&u)).await;
            let _ = other.redownload_items(&[1, 2]).await;
            other.resume_all().await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    let mut wechsel = 0;
    while Instant::now() < end {
        on.store([0, 2, 0, 3][rng.usize(0..4)], Ordering::SeqCst);
        if rng.bool() {
            m.check_network().await;
        }
        wechsel += 1;
        tokio::time::sleep(Duration::from_millis(rng.u64(0..250))).await;
    }
    nebenher.await.unwrap();
    on.store(2, Ordering::SeqCst);
    let t = Instant::now();
    while m.list().unwrap().iter().any(|i| i.state != State::Done) {
        assert!(t.elapsed() < Duration::from_secs(60), "Startwert {seed}: {:#?}", m.list().unwrap().first());
        m.resume_all().await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut von: HashMap<IpAddr, usize> = HashMap::new();
    for p in srv.stats.peers.lock().unwrap().iter() {
        *von.entry(*p).or_default() += 1;
    }
    println!("{wechsel} Wechsel, Verbindungen: {von:?}");
    assert!(von.keys().all(|p| [[127, 0, 0, 2], [127, 0, 0, 3]].map(IpAddr::from).contains(p)), "Startwert {seed}: {von:?}");
    for i in m.list().unwrap() {
        assert_eq!(sha256_file(Path::new(&i.path)), expected_sha256(size), "Startwert {seed}: {}", i.filename);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn vpn_wechsel_unter_last_laesst_nichts_ungebunden_hinaus() {
    vpn_wechsel(6).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "langer Lauf, Aufruf siehe oben"]
async fn vpn_wechsel_lang() {
    vpn_wechsel(std::env::var("VELO_SEKUNDEN").ok().and_then(|s| s.parse().ok()).unwrap_or(120)).await;
}

/// Eine Pruefung mit der alten Auswahl, die erst nach dem Umstellen fertig wird, darf die neue
/// Bindung nicht wieder aufheben.
#[tokio::test(flavor = "multi_thread")]
async fn langsame_pruefung_hebt_die_neue_bindung_nicht_auf() {
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 1);
    let (hold, asked) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (h, a) = (hold.clone(), asked.clone());
    m.set_resolver(move |name| {
        if name == "B" {
            return Some([127, 0, 0, 3].into());
        }
        while h.load(Ordering::SeqCst) {
            a.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(2));
        }
        Some([127, 0, 0, 2].into())
    });
    m.set_settings(Settings { interface: Some("A".into()), ..m.settings() }).await.unwrap();
    hold.store(true, Ordering::SeqCst);
    let slow = tokio::spawn({
        let m = m.clone();
        async move { m.check_network().await }
    });
    while !asked.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let change = tokio::spawn({
        let m = m.clone();
        async move { m.set_settings(Settings { interface: Some("B".into()), ..m.settings() }).await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    hold.store(false, Ordering::SeqCst);
    slow.await.unwrap();
    change.await.unwrap().unwrap();
    assert_eq!(m.engine().bind(), Some([127, 0, 0, 3].into()));
    m.net_guard().unwrap();
}

// ---- Volle Platte ----

#[tokio::test(flavor = "multi_thread")]
async fn volle_platte_behaelt_den_stand_und_laedt_spaeter_weiter() {
    let size = 8 * MB;
    let srv = spawn(Config::new(size)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 2);
    let (voll, geschrieben) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicUsize::new(0)));
    let (v, g) = (voll.clone(), geschrieben.clone());
    m.set_free_space(move |_| Some(if v.load(Ordering::SeqCst) && g.load(Ordering::SeqCst) as u64 >= 4 * MB { 0 } else { u64::MAX / 2 }));
    let v = voll.clone();
    m.engine().set_fault(move |s| match s {
        Step::Write(n) if geschrieben.fetch_add(n, Ordering::SeqCst) as u64 >= 4 * MB && v.load(Ordering::SeqCst) => {
            Err(ErrorKind::StorageFull.into())
        }
        _ => Ok(()),
    });
    let it = m.add(&srv.url("/file"), named("a.bin".into())).await.unwrap();
    let it = until(&m, it.id, |i| i.state == State::Queued && i.error.is_some()).await;
    assert!(it.error.as_deref().unwrap().starts_with("Wartet auf Platz auf "), "{it:?}");
    assert_eq!(std::fs::metadata(&it.path).unwrap().len(), 0, "unter dem Namen liegt nur der Platzhalter");
    until(&m, it.id, |i| i.done >= 3 * MB).await;
    voll.store(false, Ordering::SeqCst);
    let before = srv.stats.bytes_sent.load(Ordering::SeqCst);
    m.resume(it.id).await.unwrap();
    until(&m, it.id, |i| i.state == State::Done).await;
    let more = srv.stats.bytes_sent.load(Ordering::SeqCst) - before;
    assert!(more <= 6 * MB, "von vorn geladen: {more}");
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size));
}

/// Die Platte meldet beim Sichern einen Fehler, ein Teil der Daten ist nie angekommen. Velo darf
/// die Datei nicht fuer vollstaendig halten.
#[tokio::test(flavor = "multi_thread")]
async fn nicht_gesicherte_daten_gelten_nicht_als_geladen() {
    let size = 2 * MB;
    let srv = spawn(Config::new(size)).await;
    let dir = tempfile::tempdir().unwrap();
    let m = open(dir.path(), 2);
    let defekt = Arc::new(AtomicBool::new(true));
    let d = defekt.clone();
    m.engine().set_fault(move |s| match s {
        Step::Sync if d.load(Ordering::SeqCst) => Err(ErrorKind::Other.into()),
        _ => Ok(()),
    });
    let it = m.add(&srv.url("/file"), named("a.bin".into())).await.unwrap();
    let it = until(&m, it.id, |i| i.state == State::Failed).await;
    let part = velo_engine::part_path(Path::new(&it.path));
    let mut data = std::fs::read(&part).unwrap();
    data[MB as usize..].fill(0);
    std::fs::write(&part, data).unwrap();
    defekt.store(false, Ordering::SeqCst);
    m.resume(it.id).await.unwrap();
    until(&m, it.id, |i| i.state == State::Done).await;
    assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(size));
}
