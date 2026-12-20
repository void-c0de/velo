//! Zeigt, was der allgemeine Aufloeser auf einer echten Seite findet (laedt nichts herunter).
//! Aufruf: cargo run -p velo-hosters --example find -- <Adresse>...
use velo_engine::{Engine, EngineConfig};
use velo_hosters::generic::{Found, Options, discover};

#[tokio::main]
async fn main() {
    let client = Engine::new(EngineConfig::default()).unwrap().page_client().unwrap();
    for url in std::env::args().skip(1) {
        let opts =
            Options { hoster: velo_links::classify(&url) == velo_links::Kind::Hoster, ..Default::default() };
        match discover(&client, &url, &[], opts).await {
            Ok(Found::File(f)) => println!("{url}\n  Datei: {:?} {:?} {}", f.filename, f.size, f.url),
            Ok(Found::Files(f)) => println!("{url}\n  {} Dateien, z. B. {:?}", f.len(), f[0].filename),
            Ok(o) => println!("{url}\n  {o:?}"),
            Err(e) => println!("{url}\n  Fehler: {e}"),
        }
    }
}
