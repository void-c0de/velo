//! Zeigt, ueber welchen Weg gebundene Verbindungen laufen (fragt nur Mullvads Pruefdienst).
//! Aufruf: cargo run -p velo-engine --example vpncheck -- "Mullvad" ["Ethernet 2" ...]
use velo_engine::{Engine, EngineConfig, net};

#[tokio::main]
async fn main() {
    for name in std::env::args().skip(1) {
        let eng = Engine::new(EngineConfig::default()).unwrap();
        let Some(ip) = net::resolve(&name) else {
            println!("{name}: nicht verbunden");
            continue;
        };
        eng.set_bind(Some(ip)).unwrap();
        for url in ["https://ipv4.am.i.mullvad.net/connected", "https://ipv6.am.i.mullvad.net/connected", "http://[2606:4700:4700::1111]/"] {
            let r = match eng.client().get(url).timeout(std::time::Duration::from_secs(8)).send().await {
                // Adressen nicht ausgeben, nur das Ergebnis
                Ok(r) => r.text().await.unwrap_or_default().split(['(', '.']).next().unwrap_or("").trim().chars().take(60).collect(),
                Err(_) => "keine Verbindung".to_string(),
            };
            println!("{name} -> {url}: {r}");
        }
    }
}
