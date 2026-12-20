//! Prueft Links wie der LinkGrabber (laedt nichts herunter).
//! Aufruf: cargo run -p velo-core --example check -- [--mal N] <Adresse>...
use velo_core::{Manager, Settings};

#[tokio::main]
async fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut times = 1;
    if args.first().is_some_and(|a| a == "--mal") {
        times = args[1].parse().expect("Zahl nach --mal");
        args.drain(..2);
    }
    let dir = std::env::temp_dir().join(format!("velo-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let m = Manager::open(&dir.join("velo.db"), Settings::new(dir.clone())).unwrap();
    for url in args {
        let mut jobs = tokio::task::JoinSet::new();
        for _ in 0..times {
            let (m, url) = (m.clone(), url.clone());
            jobs.spawn(async move { m.check_link(&url).await });
        }
        while let Some(c) = jobs.join_next().await {
            let c = c.unwrap();
            println!("{:?} {:?} {:?} {:?}", c.status, c.filename, c.size, c.message);
        }
    }
    drop(m);
    let _ = std::fs::remove_dir_all(dir);
}
