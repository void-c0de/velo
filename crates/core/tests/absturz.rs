//! Absturz an jeder Stelle: Ein Kindprozess (dieses Testprogramm noch einmal) laedt und wird hart
//! beendet, danach neu gestartet, bis alles fertig ist.
//!
//! Langer Lauf: `cargo test -p velo-core --test absturz -- --ignored --nocapture`
//! Anderer Zufall: `VELO_SEED=123`, mehr Abstuerze: `VELO_KILLS=500`.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use velo_core::{AddOptions, Manager, Settings, State};
use velo_engine::Step;
use velo_testserver::{Config, expected_sha256, sha256_file, spawn};

const MB: u64 = 1 << 20;
const SIZE: u64 = 2 * MB + 11;
const FILES: usize = 4;
/// Endet der Kindprozess damit, ist er an der gewuenschten Stelle "abgestuerzt"
const CRASHED: i32 = 77;

fn name(s: Step) -> &'static str {
    match s {
        Step::Write(_) => "Write",
        Step::Sync => "Sync",
        Step::Publish => "Publish",
        Step::Published => "Published",
        Step::Reserved => "Reserved",
        Step::Removed => "Removed",
    }
}

/// Laeuft nur als Kindprozess, sonst sofort fertig.
#[tokio::test(flavor = "multi_thread")]
async fn kindprozess() {
    let Ok(dir) = std::env::var("VELO_ABSTURZ_DIR") else { return };
    let (dir, url) = (Path::new(&dir), std::env::var("VELO_ABSTURZ_URL").unwrap());
    let at = std::env::var("VELO_ABSTURZ_AN").unwrap_or_default();
    let s = Settings { max_parallel: 3, connections: 3, auto_parallel: false, ..Settings::new(dir.join("dl")) };
    let m = Manager::open(&dir.join("velo.db"), s).unwrap();
    if let Some((step, n)) = at.split_once(':') {
        let (step, n, count) = (step.to_string(), n.parse::<usize>().unwrap(), AtomicUsize::new(1));
        m.engine().set_fault(move |s| {
            if name(s) == step && count.fetch_add(1, Ordering::SeqCst) == n {
                // Beendet alle Threads sofort, ohne irgendetwas aufzuraeumen
                std::process::exit(CRASHED);
            }
            Ok(())
        });
    }
    let _loop = m.spawn_loop(|_| {});
    let has = |name: &str| m.list().unwrap().into_iter().find(|i| i.filename == name);
    let add = async |name: &str| {
        let opts = AddOptions { filename: Some(name.into()), start: true, ..Default::default() };
        m.add(&format!("{url}?{name}"), opts).await.unwrap()
    };
    for i in 0..FILES {
        let name = format!("d{i}.bin");
        if has(&name).is_none() {
            add(&name).await;
        }
        if i == 1 {
            // Angefangen und gleich wieder entfernt
            let it = if let Some(it) = has("weg.bin") { it } else { add("weg.bin").await };
            for _ in 0..100 {
                if std::fs::metadata(velo_engine::part_path(Path::new(&it.path))).is_ok() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            m.remove(it.id, true).await.unwrap();
        }
    }
    m.resume_all().await.unwrap();
    while m.list().unwrap().iter().any(|i| i.state != State::Done) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    std::process::exit(0);
}

/// Endet spaetestens mit dem Test, auch wenn der scheitert.
struct Kind(Child);

impl Drop for Kind {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn kind(dir: &Path, url: &str, at: &str) -> Kind {
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "kindprozess", "--nocapture"])
        .env("VELO_ABSTURZ_DIR", dir)
        .env("VELO_ABSTURZ_URL", url)
        .env("VELO_ABSTURZ_AN", at)
        .stdout(Stdio::null())
        .spawn();
    Kind(child.unwrap())
}

async fn ende(c: &mut Kind, was: &str) -> i32 {
    let t = Instant::now();
    loop {
        if let Some(s) = c.0.try_wait().unwrap() {
            return s.code().unwrap_or(-1);
        }
        if t.elapsed() > Duration::from_secs(120) {
            panic!("{was}: Kindprozess haengt");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn dateien(dir: &Path) -> BTreeSet<String> {
    let Ok(all) = std::fs::read_dir(dir.join("dl")) else { return BTreeSet::new() };
    all.map(|e| e.unwrap().file_name().into_string().unwrap()).collect()
}

/// Unter einem fertigen Namen liegt nur die ganze Datei oder ein leerer Platzhalter.
fn pruefe_fertige(dir: &Path, was: &str) {
    for n in dateien(dir).iter().filter(|n| !n.ends_with(".velo-part")) {
        let p = dir.join("dl").join(n);
        if std::fs::metadata(&p).unwrap().len() > 0 {
            assert_eq!(sha256_file(&p), expected_sha256(SIZE), "{was}: {n} ist unvollstaendig");
        }
    }
}

fn pruefe_ende(dir: &Path, was: &str) {
    pruefe_fertige(dir, was);
    let soll: BTreeSet<String> = (0..FILES).map(|i| format!("d{i}.bin")).collect();
    assert_eq!(dateien(dir), soll, "{was}: verwaiste oder fehlende Dateien");
    assert!(soll.iter().all(|n| std::fs::metadata(dir.join("dl").join(n)).unwrap().len() == SIZE), "{was}");
}

fn server() -> Config {
    Config { throttle_bps: Some(2 * MB), ..Config::new(SIZE) }
}

#[tokio::test(flavor = "multi_thread")]
async fn absturz_an_jeder_heiklen_stelle() {
    let srv = spawn(server()).await;
    let orte = [
        "Reserved:1", "Reserved:4", "Write:1", "Write:9", "Write:25", "Sync:1", "Publish:1", "Published:1",
        "Published:3", "Removed:1",
    ];
    for viele in orte.chunks(5) {
        let laeufe = viele.iter().map(async |ort| {
            let dir = tempfile::tempdir().unwrap();
            let code = ende(&mut kind(dir.path(), &srv.url("/file"), ort), ort).await;
            assert_eq!(code, CRASHED, "{ort} nie erreicht");
            pruefe_fertige(dir.path(), ort);
            assert_eq!(ende(&mut kind(dir.path(), &srv.url("/file"), ""), ort).await, 0, "{ort}");
            pruefe_ende(dir.path(), ort);
        });
        futures_util::future::join_all(laeufe).await;
    }
}

/// Eine einzige Liste, immer wieder zu zufaelligen Zeiten und an zufaelligen Stellen beendet.
async fn zufaellig(kills: usize) {
    let seed = std::env::var("VELO_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(20_261_220);
    println!("Startwert: VELO_SEED={seed}");
    let mut rng = fastrand::Rng::with_seed(seed);
    let srv = spawn(server()).await;
    let url = srv.url("/file");
    let mut left = kills;
    let mut runde = 0;
    while left > 0 {
        runde += 1;
        let dir = tempfile::tempdir().unwrap();
        loop {
            let ort = ["Write", "Write", "Write", "Sync", "Publish", "Published", "Reserved", "Removed"][rng.usize(0..8)];
            let ort = format!("{ort}:{}", rng.usize(1..if ort == "Write" { 60 } else { 4 }));
            let nach = Duration::from_millis(rng.u64(0..1500));
            let zeit = rng.bool();
            let was = format!("Startwert {seed}, Liste {runde}, noch {left}, {}", if zeit { format!("{nach:?}") } else { ort.clone() });
            let mut c = kind(dir.path(), &url, if zeit { "" } else { &ort });
            if zeit {
                tokio::time::sleep(nach).await;
                let _ = c.0.kill(); // TerminateProcess
            }
            let code = ende(&mut c, &was).await;
            pruefe_fertige(dir.path(), &was);
            assert!(zeit || code == 0 || code == CRASHED, "{was}: Ende mit {code}");
            left = left.saturating_sub((code != 0) as usize);
            if code == 0 || left == 0 {
                break;
            }
        }
        assert_eq!(ende(&mut kind(dir.path(), &url, ""), "Schluss").await, 0);
        pruefe_ende(dir.path(), &format!("Startwert {seed}, Liste {runde}"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn zufaellige_abstuerze() {
    zufaellig(12).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "langer Lauf, Aufruf siehe oben"]
async fn zufaellige_abstuerze_lang() {
    zufaellig(std::env::var("VELO_KILLS").ok().and_then(|s| s.parse().ok()).unwrap_or(200)).await;
}
