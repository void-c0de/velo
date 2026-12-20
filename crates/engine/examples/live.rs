//! Echter Download zum Messen: cargo run --release -p velo-engine --example live -- URL ZIEL [VERBINDUNGEN]
use std::time::{Duration, Instant};
use velo_engine::{Engine, EngineConfig, Request};

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    let eng = Engine::new(EngineConfig::default()).unwrap();
    let info = eng.probe(&a[1], &Default::default()).await.unwrap();
    let mut req = Request::new(info, &a[2]);
    req.connections = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(8);
    let t0 = Instant::now();
    let mut d = eng.start(req).unwrap();
    let mut last = 0;
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let p = d.progress();
        eprintln!("{:5.1}s  {:4} MiB  {:6.1} MiB/s  Verb.={}", t0.elapsed().as_secs_f64(), p.done >> 20, (p.done - last) as f64 * 2.0 / 1048576.0, p.connections);
        last = p.done;
        if let Some(r) = d.try_result() { r.unwrap(); break; }
    }
    let s = t0.elapsed().as_secs_f64();
    eprintln!("FERTIG {:.2}s  Schnitt {:.1} MiB/s  Spitze Verb.={}", s, last as f64 / s / 1048576.0, d.peak_connections());
}
