use velo_engine::net::{BoundDns, interfaces, resolve};

#[cfg(windows)]
#[test]
fn freier_speicherplatz_wird_gelesen() {
    let free = velo_engine::disk::free_space(&std::env::temp_dir().join("gibt/es/noch/nicht.bin")).unwrap();
    assert!(free > 0);
}

/// Ist die gebundene Adresse weg, wird auch kein Name mehr nachgeschlagen: sonst saehe der
/// Provider zwar nicht den Inhalt, aber den Namen der Seite.
#[tokio::test]
async fn namen_nur_nachschlagen_solange_die_schnittstelle_da_ist() {
    assert!(BoundDns("192.0.2.77".parse().unwrap()).lookup("localhost").await.is_err());
    assert!(BoundDns(velo_engine::net::BLOCKED).lookup("localhost").await.is_err());
    assert!(!BoundDns("127.0.0.1".parse().unwrap()).lookup("localhost").await.unwrap().is_empty());
    if let Some(ip) = interfaces().iter().flat_map(|i| &i.ips).next() {
        assert!(BoundDns(*ip).lookup("localhost").await.is_ok());
    }
}

#[test]
fn schnittstellen_werden_gefunden() {
    let list = interfaces();
    for i in &list {
        eprintln!("SCHNITTSTELLE {:?} -> {:?}", i.name, i.ips);
    }
    assert!(!list.is_empty(), "keine Schnittstelle gefunden");
    // Loopback ist ausgeblendet, alle Eintraege haben mindestens eine Adresse
    assert!(list.iter().all(|i| !i.ips.is_empty() && i.ips.iter().all(|a| !a.is_loopback())));
    // Aufloesen nach Name liefert eine Adresse der Schnittstelle (IPv4 bevorzugt)
    let first = &list[0];
    let ip = resolve(&first.name).expect("Name nicht aufloesbar");
    assert!(first.ips.contains(&ip));
    if first.ips.iter().any(|a| a.is_ipv4()) {
        assert!(ip.is_ipv4());
    }
    assert_eq!(resolve("gibt-es-nicht-xyz"), None);
}
