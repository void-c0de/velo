//! Startet den echten Host-Prozess wie der Browser: Rahmen auf stdin, Antwort auf stdout.
#![cfg(windows)]

use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::process::Command;
use velo_bridge::{Reply, Request, pipe, read_msg, write_msg};

/// Datenordner ohne gewaehltes VPN. Nie den echten des Benutzers fragen.
async fn ask_host(pipe_name: &str, exe: &str, req: &Request) -> Reply {
    ask_host_in(tempfile::tempdir().unwrap().path(), pipe_name, exe, req).await
}

async fn ask_host_in(data: &std::path::Path, pipe_name: &str, exe: &str, req: &Request) -> Reply {
    let mut child = Command::new(env!("CARGO_BIN_EXE_velo-host"))
        .arg("chrome-extension://test/") // so ruft Chrome auf
        .env("VELO_PIPE", pipe_name)
        .env("VELO_EXE", exe)
        .env("VELO_DATA", data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    write_msg(&mut stdin, req).await.unwrap();
    drop(stdin); // Chrome schliesst stdin nach einer Nachricht
    let mut out = child.stdout.take().unwrap();
    let r: Reply = tokio::time::timeout(Duration::from_secs(15), read_msg(&mut out)).await.unwrap().unwrap().unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(5), child.wait()).await.unwrap().unwrap().success());
    r
}

#[tokio::test(flavor = "multi_thread")]
async fn leitet_an_laufende_app_weiter() {
    let name = format!(r"\\.\pipe\velo-hosttest-{}", std::process::id());
    let n2 = name.clone();
    let srv = tokio::spawn(async move {
        pipe::serve(&n2, |req| async move {
            match req {
                Request::Grab { text, headers, .. } => {
                    Reply { info: Some(format!("{text}|{}", headers.len())), ..Reply::ok() }
                }
                _ => Reply::ok(),
            }
        })
        .await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let r = ask_host(
        &name,
        "gibtsnicht.exe",
        &Request::Grab { text: "hallo".into(), html: None, page: None, headers: vec![("Cookie".into(), "a=1".into())] },
    )
    .await;
    assert!(r.ok, "{r:?}");
    assert_eq!(r.info.as_deref(), Some("hallo|1"));
    srv.abort();
}

/// Die Erweiterung aus aelteren Fassungen nennt sich nicht selbst, das holt der Host nach.
#[tokio::test(flavor = "multi_thread")]
async fn sagt_der_app_aus_welchem_browser_es_kommt() {
    let name = format!(r"\\.\pipe\velo-hosttest-von-{}", std::process::id());
    let n2 = name.clone();
    let srv = tokio::spawn(async move {
        pipe::serve_from(&n2, |m| async move { Reply { info: m.from.and_then(|f| f.browser), ..Reply::ok() } }).await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(ask_host(&name, "gibtsnicht.exe", &Request::Ping).await.info.as_deref(), Some("chromium"));
    srv.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn ohne_app_klare_meldung() {
    let name = format!(r"\\.\pipe\velo-hosttest-leer-{}", std::process::id());
    // Ping startet Velo nicht
    let t = Instant::now();
    let r = ask_host(&name, "gibtsnicht.exe", &Request::Ping).await;
    assert!(!r.ok);
    assert!(r.error.as_deref().unwrap_or("").contains("Velo läuft nicht"), "{r:?}");
    assert!(t.elapsed() < Duration::from_secs(3), "zu langsam: {:?}", t.elapsed());
    // Download: will Velo starten, das gibt es aber nicht
    let r = ask_host(&name, "C:/gibtsnicht/velo.exe", &Request::Download { url: "https://a.de/x.zip".into(), filename: None, headers: vec![], job: None, dir: None, target: None, page: None }).await;
    assert!(!r.ok);
    assert!(r.error.as_deref().unwrap_or("").contains("nicht starten"), "{r:?}");
}

fn download() -> Request {
    Request::Download { url: "https://a.de/x.zip".into(), filename: None, headers: vec![], job: None, dir: None, target: None, page: None }
}

/// Alles, worauf der Browser selbst laden koennte, wenn Velo fehlt
fn requests() -> Vec<Request> {
    vec![Request::Ping, Request::Job { token: String::new(), event: "clicked".into() }, download()]
}

/// Velo aus und das gewaehlte VPN fehlt: Der Browser darf nicht ungeschuetzt selbst laden.
#[tokio::test(flavor = "multi_thread")]
async fn ohne_app_sperrt_ein_gewaehltes_vpn() {
    let name = format!(r"\\.\pipe\velo-hosttest-vpn-{}", std::process::id());
    let dir = tempfile::tempdir().unwrap();
    // Leerer Name: Merkzettel unlesbar
    for adapter in ["Velo-Test-gibt-es-nicht", ""] {
        velo_bridge::vpn::remember(dir.path(), Some(adapter)).unwrap();
        for req in requests() {
            let r = ask_host_in(dir.path(), &name, "C:/gibtsnicht/velo.exe", &req).await;
            assert_eq!((r.ok, r.blocked, r.vpn), (false, true, Some(true)), "{adapter:?} {req:?}: {r:?}");
            assert!(r.error.as_deref().unwrap_or("").contains("VPN"), "{r:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ohne_app_und_ohne_vpn_wird_nie_gesperrt() {
    let name = format!(r"\\.\pipe\velo-hosttest-frei-{}", std::process::id());
    for req in requests() {
        let r = ask_host(&name, "C:/gibtsnicht/velo.exe", &req).await;
        assert_eq!((r.ok, r.blocked, r.vpn), (false, false, Some(false)), "{req:?}: {r:?}");
    }
}

/// Nach der Aktualisierung von einer Fassung ohne Merkzettel hat Velo noch nie gestartet:
/// Dann entscheidet die Datenbank, auch waehrend Velo sie gerade offen hat.
#[tokio::test(flavor = "multi_thread")]
async fn ohne_merkzettel_gilt_velos_datenbank() {
    use velo_core::{Manager, Settings};
    let name = format!(r"\\.\pipe\velo-hosttest-bestand-{}", std::process::id());
    let dir = tempfile::tempdir().unwrap();
    let defaults = Settings::new(dir.path().into());
    let mgr = Manager::open(&dir.path().join(velo_bridge::vpn::DB), defaults.clone()).unwrap();
    let ask = async |want: (bool, bool, Option<bool>), when: &str| {
        for req in requests() {
            let r = ask_host_in(dir.path(), &name, "C:/gibtsnicht/velo.exe", &req).await;
            assert_eq!((r.ok, r.blocked, r.vpn), want, "{when}, {req:?}: {r:?}");
        }
    };
    let (locked, free) = ((false, true, Some(true)), (false, false, Some(false)));
    ask(free, "nie Einstellungen gespeichert").await;
    mgr.set_settings(Settings { interface: Some("Velo-Test-gibt-es-nicht".into()), ..defaults.clone() }).await.unwrap();
    ask(locked, "gewaehlt, Datenbank offen").await;
    drop(mgr);
    ask(locked, "gewaehlt, Datenbank geschlossen").await;
    let mgr = Manager::open(&dir.path().join(velo_bridge::vpn::DB), defaults.clone()).unwrap();
    mgr.set_settings(defaults).await.unwrap();
    ask(free, "abgewaehlt").await;
    assert_eq!(velo_bridge::vpn::chosen(dir.path()), None, "kein Merkzettel im Spiel");
}

/// Datenbank kaputt, kein Merkzettel: Der Host behauptet nicht, es sei keins gewaehlt. Er sperrt
/// auch nicht selbst, denn vielleicht war nie eins gewaehlt. Das entscheidet die Erweiterung.
#[tokio::test(flavor = "multi_thread")]
async fn unlesbare_datenbank_heisst_unbekannt() {
    let name = format!(r"\\.\pipe\velo-hosttest-kaputt-{}", std::process::id());
    for content in [&b"keine Datenbank, nur Text".repeat(100)[..], b""] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(velo_bridge::vpn::DB), content).unwrap();
        for req in requests() {
            let r = ask_host_in(dir.path(), &name, "C:/gibtsnicht/velo.exe", &req).await;
            assert_eq!((r.ok, r.blocked, r.vpn, r.unsure), (false, false, None, true), "{req:?}: {r:?}");
        }
    }
}

/// Wie bei laufendem Velo: Ist die Schnittstelle verbunden, darf der Browser laden.
#[tokio::test(flavor = "multi_thread")]
async fn ohne_app_mit_verbundenem_vpn_bleibt_der_browser_frei() {
    let up = if_addrs::get_if_addrs().unwrap().into_iter().find(|a| !a.is_loopback() && a.is_oper_up());
    let Some(up) = up else { return }; // Rechner ohne Netz
    let name = format!(r"\\.\pipe\velo-hosttest-online-{}", std::process::id());
    let dir = tempfile::tempdir().unwrap();
    velo_bridge::vpn::remember(dir.path(), Some(&up.name)).unwrap();
    let r = ask_host_in(dir.path(), &name, "C:/gibtsnicht/velo.exe", &download()).await;
    assert_eq!((r.ok, r.blocked, r.vpn), (false, false, Some(true)), "{r:?}");
}

/// Antwortet Velo, gilt seine Antwort. Haengt es, gilt der Merkzettel.
#[tokio::test(flavor = "multi_thread")]
async fn abgestuerztes_velo_gibt_den_browser_nicht_frei() {
    use tokio::net::windows::named_pipe::ServerOptions;
    let name = format!(r"\\.\pipe\velo-hosttest-absturz-{}", std::process::id());
    let server = ServerOptions::new().first_pipe_instance(true).create(&name).unwrap();
    let dying = tokio::spawn(async move {
        server.connect().await.unwrap();
        drop(server); // ohne Antwort weg
    });
    let dir = tempfile::tempdir().unwrap();
    velo_bridge::vpn::remember(dir.path(), Some("Velo-Test-gibt-es-nicht")).unwrap();
    let r = ask_host_in(dir.path(), &name, "C:/gibtsnicht/velo.exe", &download()).await;
    assert!(r.blocked, "{r:?}");
    dying.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn startet_velo_bei_bedarf() {
    // "Velo" ist hier ein Prozess, der verzoegert die Pipe oeffnet: wir starten den Host selbst
    // im Server-Modus? Nein: ein Hilfsprozess = dieser Test-Binary mit Umgebungsvariable.
    if let Ok(name) = std::env::var("VELO_FAKE_APP_PIPE") {
        // Kindprozess: nach 500 ms Server starten, 10 s laufen
        tokio::time::sleep(Duration::from_millis(500)).await;
        let _ = tokio::time::timeout(Duration::from_secs(10), pipe::serve(&name, |_| async {
            Reply { info: Some("gestartet".into()), ..Reply::ok() }
        }))
        .await;
        return;
    }
    let name = format!(r"\\.\pipe\velo-hosttest-start-{}", std::process::id());
    // Wrapper-Skript: startet diese Test-Binary als "Velo"
    let dir = std::env::temp_dir().join(format!("velo-host-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cmd = dir.join("fake-velo.cmd");
    let me = std::env::current_exe().unwrap();
    std::fs::write(
        &cmd,
        format!(
            "@echo off\r\nset VELO_FAKE_APP_PIPE={name}\r\n\"{}\" startet_velo_bei_bedarf --exact --nocapture\r\n",
            me.display()
        ),
    )
    .unwrap();
    let r = ask_host(&name, cmd.to_str().unwrap(), &Request::Download { url: "https://a.de/x.zip".into(), filename: None, headers: vec![], job: None, dir: None, target: None, page: None }).await;
    assert!(r.ok, "{r:?}");
    assert_eq!(r.info.as_deref(), Some("gestartet"));
    let _ = std::fs::remove_dir_all(&dir);
}
