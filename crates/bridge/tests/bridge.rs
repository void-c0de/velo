use std::time::Duration;

use velo_bridge::{Reply, Request, read_frame, read_msg, write_frame, write_msg};

#[tokio::test]
async fn rahmen_hin_und_zurueck() {
    let (mut a, mut b) = tokio::io::duplex(1 << 20);
    let msgs = vec![
        Request::Ping,
        Request::Grab {
            text: "https://example.com/a.zip".into(),
            html: Some("<a href=\"/b.zip\">b</a>".into()),
            page: Some("https://example.com/".into()),
            headers: vec![("Cookie".into(), "sid=1".into())],
        },
        Request::Download { url: "https://example.com/c.iso".into(), filename: Some("c.iso".into()), headers: vec![], job: None, dir: None, target: None, page: None },
        Request::Job { token: "abc".into(), event: "claim".into() },
    ];
    for m in &msgs {
        write_msg(&mut a, m).await.unwrap();
    }
    drop(a);
    for m in &msgs {
        let got: Request = read_msg(&mut b).await.unwrap().unwrap();
        assert_eq!(&got, m);
    }
    // sauberes Ende
    assert!(read_msg::<_, Request>(&mut b).await.unwrap().is_none());
}

#[tokio::test]
async fn format_wie_vom_browser() {
    // Genau so schickt die Erweiterung (JSON, Header als Paare, unbekannte Felder egal)
    let js = r#"{"cmd":"grab","text":"x","headers":[["Referer","https://a.de/"]],"neu":1}"#;
    let r: Request = serde_json::from_str(js).unwrap();
    assert_eq!(r, Request::Grab { text: "x".into(), html: None, page: None, headers: vec![("Referer".into(), "https://a.de/".into())] });
    let r: Request = serde_json::from_str(r#"{"cmd":"ping"}"#).unwrap();
    assert_eq!(r, Request::Ping);
    let r: Request = serde_json::from_str(r#"{"cmd":"download","url":"https://a.de/x.zip"}"#).unwrap();
    assert_eq!(r, Request::Download { url: "https://a.de/x.zip".into(), filename: None, headers: vec![], job: None, dir: None, target: None, page: None });
    // Antwort
    let j = serde_json::to_string(&Reply::err("kaputt")).unwrap();
    assert_eq!(j, r#"{"ok":false,"error":"kaputt"}"#);
    let j = serde_json::to_string(&Reply::ok()).unwrap();
    assert!(j.starts_with(r#"{"ok":true,"version":""#), "{j}");
    // So liest es die Erweiterung (vpnAfter, mayGiveBack)
    let j = serde_json::to_string(&Reply { vpn: Some(true), ..Reply::blocked("zu") }).unwrap();
    assert_eq!(j, r#"{"ok":false,"error":"zu","blocked":true,"vpn":true}"#);
    let j = serde_json::to_string(&Reply { vpn: Some(false), ..Reply::err("aus") }).unwrap();
    assert_eq!(j, r#"{"ok":false,"error":"aus","vpn":false}"#);
    let j = serde_json::to_string(&Reply { unsure: true, ..Reply::err("aus") }).unwrap();
    assert_eq!(j, r#"{"ok":false,"error":"aus","unsure":true}"#);
}

/// Alte und neue Fassungen muessen sich in beide Richtungen verstehen.
#[test]
fn absender_ist_abwaertskompatibel() {
    use velo_bridge::{Client, Envelope};
    let download = r#"{"cmd":"download","url":"https://a.de/x.zip","headers":[["A","b"]]}"#;
    let old: Envelope = serde_json::from_str(download).unwrap();
    assert_eq!(old.from, None);
    assert_eq!(old.req, serde_json::from_str(download).unwrap());
    assert_eq!(serde_json::to_value(&old).unwrap(), serde_json::to_value(&old.req).unwrap());

    for req in [Request::Ping, old.req] {
        let new = Envelope { req: req.clone(), from: Some(Client { browser: Some("edge".into()), version: Some("0.2.4".into()) }) };
        let js = serde_json::to_string(&new).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&js).unwrap(), req, "aeltere Fassung");
        assert_eq!(serde_json::from_str::<Envelope>(&js).unwrap(), new);
    }
    assert!(serde_json::from_str::<Envelope>(r#"{"cmd":"gibtsnicht"}"#).is_err());
}

/// Seite des Klicks: aeltere Erweiterungen schicken sie nicht, aeltere Velo-Fassungen ueberlesen sie.
#[test]
fn seite_des_klicks_ist_abwaertskompatibel() {
    #[derive(serde::Deserialize)]
    #[serde(tag = "cmd", rename_all = "lowercase")]
    enum Before {
        Download { url: String, target: Option<String> },
    }
    let js = r#"{"cmd":"download","url":"https://a.de/x.zip","job":null,"page":"https://a.de/liste?s=2"}"#;
    let new: velo_bridge::Envelope = serde_json::from_str(js).unwrap();
    let Request::Download { page, .. } = &new.req else { panic!("{new:?}") };
    assert_eq!(page.as_deref(), Some("https://a.de/liste?s=2"));
    // So reicht es der Host an Velo weiter
    let passed = serde_json::to_string(&new).unwrap();
    assert_eq!(serde_json::from_str::<velo_bridge::Envelope>(&passed).unwrap(), new);
    let Before::Download { url, target } = serde_json::from_str(&passed).unwrap();
    assert_eq!((url.as_str(), target), ("https://a.de/x.zip", None));

    for old in [r#"{"cmd":"download","url":"https://a.de/x.zip"}"#, r#"{"cmd":"download","url":"https://a.de/x.zip","page":null}"#] {
        assert!(matches!(serde_json::from_str(old).unwrap(), Request::Download { page: None, .. }), "{old}");
    }
}

#[test]
fn merkzettel_zum_gewaehlten_vpn() {
    use velo_bridge::vpn::{chosen, remember};
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    // Nie gewaehlt: kein Ordner, keine Datei, nichts abzuwaehlen
    assert_eq!(chosen(&d.join("fehlt")), None);
    assert_eq!(chosen(d), None);
    remember(d, None).unwrap();
    remember(&d.join("fehlt"), None).unwrap();
    for name in ["Mullvad", "Ethernet 2", "Büro – VPN „A“"] {
        remember(d, Some(name)).unwrap();
        remember(d, Some(name)).unwrap();
        assert_eq!(chosen(d).as_deref(), Some(name));
    }
    remember(d, None).unwrap();
    assert_eq!(chosen(d), None);
    assert!(remember(&d.join("fehlt"), Some("Mullvad")).is_err(), "Fehler beim Merken geht unter");
}

/// Im Zweifel gesperrt: Die Datei ist da, sagt aber nichts.
#[test]
fn unlesbarer_merkzettel_gilt_als_gewaehlt() {
    use velo_bridge::vpn::{chosen, remember};
    let dir = tempfile::tempdir().unwrap();
    remember(dir.path(), Some("Mullvad")).unwrap();
    let file = std::fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap().path();
    std::fs::write(&file, b"").unwrap();
    assert_eq!(chosen(dir.path()).as_deref(), Some(""));
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert_eq!(chosen(dir.path()).as_deref(), Some(""));
}

#[tokio::test]
async fn kaputte_rahmen_werden_abgelehnt() {
    // Laenge > 64 MiB
    let mut big: &[u8] = &(65u32 << 20).to_le_bytes();
    assert_eq!(read_frame(&mut big).await.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    // abgeschnitten
    let mut cut: &[u8] = &[10, 0, 0, 0, b'{'];
    assert_eq!(read_frame(&mut cut).await.unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
    // kein JSON
    let mut buf = Vec::new();
    write_frame(&mut buf, b"hallo").await.unwrap();
    let mut r: &[u8] = &buf;
    assert!(read_msg::<_, Request>(&mut r).await.is_err());
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn named_pipe_rundreise() {
    use velo_bridge::pipe;
    let name = format!(r"\\.\pipe\velo-test-{}", std::process::id());
    let srv = {
        let name = name.clone();
        tokio::spawn(async move {
            pipe::serve(&name, |req| async move {
                match req {
                    Request::Grab { text, .. } => Reply { info: Some(format!("{} Zeichen", text.len())), ..Reply::ok() },
                    _ => Reply::ok(),
                }
            })
            .await
        })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;

    // zweite Instanz (z. B. zweites Velo) darf den Namen nicht uebernehmen
    let again = pipe::serve(&name, |_| async { Reply::ok() }).await;
    assert!(again.is_err(), "zweiter Server lief an");

    // mehrere Clients gleichzeitig
    let mut tasks = Vec::new();
    for i in 0..8 {
        let name = name.clone();
        tasks.push(tokio::spawn(async move {
            let r = pipe::request(&name, &Request::Grab { text: "a".repeat(i), html: None, page: None, headers: vec![] })
                .await
                .unwrap();
            assert!(r.ok);
            assert_eq!(r.info.as_deref(), Some(format!("{i} Zeichen").as_str()));
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    assert!(pipe::request(&name, &Request::Ping).await.unwrap().ok);
    srv.abort();

    // kein Server: klare Fehlermeldung statt Haengen
    let t = std::time::Instant::now();
    let e = pipe::request(r"\\.\pipe\velo-gibtsnicht", &Request::Ping).await.unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    assert!(t.elapsed() < Duration::from_secs(3));
}
