//! Native-Messaging-Host fuer die Velo-Browser-Erweiterung.
//!
//! Der Browser startet diesen Prozess, schickt Nachrichten ueber stdin und liest die
//! Antworten von stdout (4 Byte Laenge + JSON). Jede Nachricht wird ueber die Named Pipe
//! an Velo weitergereicht. Laeuft Velo nicht, wird es gestartet (ausser bei "ping").

use std::error::Error;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use velo_bridge::{Client, Envelope, Reply, Request, pipe_name, read_msg, vpn, write_msg};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let family = family(std::env::args().skip(1));
    loop {
        let reply = match read_msg::<_, Envelope>(&mut stdin).await {
            Ok(Some(mut msg)) => {
                let from = msg.from.get_or_insert_with(Client::default);
                from.browser = from.browser.take().or_else(|| family.map(Into::into));
                handle(msg).await
            }
            Ok(None) => break,
            Err(e) => refuse(format!("Ungültige Nachricht: {e}")).await,
        };
        if write_msg(&mut stdout, &reply).await.is_err() {
            break;
        }
    }
}

/// Wer den Host startet. Chrome und Verwandte nennen die Adresse der Erweiterung, Firefox ihre Kennung.
fn family(mut args: impl Iterator<Item = String>) -> Option<&'static str> {
    args.find_map(|a| match a.as_str() {
        "velo@velo.app" => Some("firefox"),
        a if a.starts_with("chrome-extension://") => Some("chromium"),
        _ => None,
    })
}

#[cfg(windows)]
async fn handle(msg: Envelope) -> Reply {
    use velo_bridge::pipe;
    let name = pipe_name();
    match pipe::request(&name, &msg).await {
        Ok(r) => return r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return refuse(format!("Verbindung zu Velo gestört: {e}")).await,
    }
    if matches!(msg.req, Request::Ping | Request::Job { .. }) {
        return refuse("Velo läuft nicht".into()).await;
    }
    let exe = velo_exe();
    if let Err(e) = launch(&exe) {
        return refuse(format!("Konnte Velo nicht starten ({}): {e}", exe.display())).await;
    }
    // warten, bis Velo seine Pipe geoeffnet hat
    let t = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(200)).await;
        match pipe::request(&name, &msg).await {
            Ok(r) => return r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && t.elapsed() < Duration::from_secs(20) => {}
            Err(e) => return refuse(format!("Velo wurde gestartet, antwortet aber nicht: {e}")).await,
        }
    }
}

#[cfg(not(windows))]
async fn handle(_msg: Envelope) -> Reply {
    Reply::err("Nur unter Windows verfügbar")
}

/// Velo antwortet nicht: Der Browser darf dann selbst laden, ausser ein gewaehltes VPN fehlt.
async fn refuse(error: String) -> Reply {
    let name = match chosen() {
        Ok(Some(name)) => name,
        Ok(None) => return Reply { vpn: Some(false), ..Reply::err(error) },
        Err(_) => return Reply { unsure: true, ..Reply::err(error) },
    };
    let reply = if connected(name).await {
        Reply::err(error)
    } else {
        Reply::blocked(format!("In Velo ist ein VPN gewählt, aber Velo ist nicht erreichbar. Der Browser lädt deshalb nicht. ({error})"))
    };
    Reply { vpn: Some(true), ..reply }
}

/// Gewaehlte Schnittstelle. Ohne Merkzettel entscheidet Velos Datenbank, denn nach einer
/// Aktualisierung gibt es ihn erst ab dem ersten Start. `Err`: nicht festzustellen.
fn chosen() -> Result<Option<String>, Box<dyn Error>> {
    #[derive(serde::Deserialize)]
    struct Settings {
        #[serde(default)]
        interface: Option<String>,
    }
    let dir = vpn::data_dir().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    if let Some(name) = vpn::chosen(&dir) {
        return Ok(Some(name));
    }
    let file = dir.join(vpn::DB);
    if !file.try_exists()? {
        return Ok(None); // Velo lief hier noch nie
    }
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    let json: Option<String> = db.query_row("SELECT value FROM kv WHERE key = 'settings'", [], |r| r.get(0)).optional()?;
    match json {
        Some(json) => Ok(serde_json::from_str::<Settings>(&json)?.interface),
        None => Ok(None), // nie etwas eingestellt
    }
}

/// Ist die Schnittstelle verbunden? Gleiche Regel wie in Velo. Antworten die Adapter nicht: nein.
async fn connected(name: String) -> bool {
    let (tx, rx) = tokio::sync::oneshot::channel();
    // Eigener Thread: Eine haengende Abfrage hielte sonst das Beenden auf
    std::thread::spawn(move || {
        let up = |a: if_addrs::Interface| a.name == name && !a.is_loopback() && a.is_oper_up();
        let _ = tx.send(if_addrs::get_if_addrs().is_ok_and(|all| all.into_iter().any(up)));
    });
    matches!(tokio::time::timeout(Duration::from_secs(3), rx).await, Ok(Ok(true)))
}

/// `VELO_EXE` oder `velo.exe` neben diesem Host.
fn velo_exe() -> PathBuf {
    if let Ok(p) = std::env::var("VELO_EXE") {
        return PathBuf::from(p);
    }
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("velo.exe"))).unwrap_or_else(|| "velo.exe".into())
}

#[cfg(windows)]
fn launch(exe: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if !exe.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "Datei nicht gefunden"));
    }
    let spawn = |flags: u32| {
        Command::new(exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags)
            .spawn()
    };
    // Aus dem Job-Objekt des Browsers loesen, sonst beendet der Browser Velo mit dem Host.
    // Erlaubt der Job das nicht, ohne Loesen starten.
    spawn(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB)
        .or_else(|_| spawn(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW))
        .map(|_| ())
}
