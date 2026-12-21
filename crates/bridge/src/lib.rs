//! Bruecke Browser-Erweiterung <-> Native Host <-> App.
//!
//! Browser und Native Host sprechen das Native-Messaging-Format: 4 Byte Laenge
//! (little endian) + UTF-8-JSON. Dasselbe Format laeuft zwischen Host und App ueber
//! eine Named Pipe, die nur lokal und nur fuer diesen Benutzer erreichbar ist.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Groesste Nachricht (Chrome erlaubt vom Browser zum Host bis 64 MiB).
pub const MAX_FRAME: u32 = 64 << 20;

pub type Headers = Vec<(String, String)>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
pub enum Request {
    /// Laeuft Velo? (Popup zeigt den Status)
    Ping,
    /// Markierte Links bzw. alle Links einer Seite: oeffnet den LinkGrabber.
    Grab {
        text: String,
        #[serde(default)]
        html: Option<String>,
        /// Seitenadresse, fuer relative Links und als Referer.
        #[serde(default)]
        page: Option<String>,
        #[serde(default)]
        headers: Headers,
    },
    /// Vom Browser uebernommener Download.
    Download {
        url: String,
        #[serde(default)]
        filename: Option<String>,
        #[serde(default)]
        headers: Headers,
        /// Kennung, wenn Velo den Tab fuer diesen Download geoeffnet hat
        #[serde(default)]
        job: Option<String>,
        /// Ordner, in dem der Browser gespeichert haette
        #[serde(default)]
        dir: Option<String>,
        /// Genau diese Datei ersetzen. Nur nach einem bestaetigten `Keep`.
        #[serde(default)]
        target: Option<String>,
        /// Volle Adresse der Seite, auf der der Nutzer geklickt hat. Nur fuer Velo, nie fuer den
        /// Dateiserver. Fehlt bei privaten Fenstern und aelteren Erweiterungen.
        #[serde(default)]
        page: Option<String>,
    },
    /// „Ersetzen“ im Browser: alte Datei schuetzen, bevor er seinen Download abbricht und sie
    /// dabei loescht. `ok` heisst: Dort lag eine Datei, sie ist in Sicherheit.
    Keep {
        path: String,
        /// Beginn des Downloads im Browser (Millisekunden seit 1970). Juengere Dateien sind seine eigenen.
        since: u64,
    },
    /// Meldung aus einem von Velo geoeffneten Tab: claim, working, captcha, stuck, closed.
    Job { token: String, event: String },
}

/// Wer schickt? Daran erkennt Velo, dass die Erweiterung eingerichtet ist.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Client {
    /// `firefox`, `chrome`, `edge` … von der Erweiterung, sonst nur die Familie (`firefox`, `chromium`) vom Host
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<String>,
    /// Fassung der Erweiterung
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// Anfrage mit Absender. Aeltere Fassungen schicken ihn nicht mit und ueberlesen ihn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    #[serde(flatten)]
    pub req: Request,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Client>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Kurzer Hinweis fuer den Nutzer (z. B. "5 Links gefunden").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<String>,
    /// Gesperrt, weil das gewaehlte VPN fehlt: der Browser darf nicht ersatzweise laden.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub blocked: bool,
    /// Ist in Velo eine Netzwerkschnittstelle (VPN) gewaehlt? Die Erweiterung merkt es sich fuer
    /// den Fall, dass auch der Host ausfaellt. `None`: unbekannt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpn: Option<bool>,
    /// Velo laeuft nicht, und der Host kann die Wahl nicht feststellen: Die Erweiterung
    /// richtet sich dann nach dem letzten bekannten Stand.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsure: bool,
}

impl Reply {
    pub fn ok() -> Self {
        Self { ok: true, version: Some(env!("CARGO_PKG_VERSION").into()), ..Default::default() }
    }
    pub fn blocked(msg: impl Into<String>) -> Self {
        Self { blocked: true, ..Self::err(msg) }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        Self { ok: false, error: Some(msg.into()), ..Default::default() }
    }
}

/// Liest einen Rahmen. `None` bei sauberem Ende vor dem naechsten Rahmen.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read(&mut len[..1]).await? {
        0 => return Ok(None),
        _ => r.read_exact(&mut len[1..]).await?,
    };
    let len = u32::from_le_bytes(len);
    if len > MAX_FRAME {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("Nachricht zu gross ({len} Bytes)")));
    }
    let mut buf = vec![0; len as usize];
    r.read_exact(&mut buf).await?;
    Ok(Some(buf))
}

pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, data: &[u8]) -> std::io::Result<()> {
    let len = u32::try_from(data.len())
        .ok()
        .filter(|l| *l <= MAX_FRAME)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "Nachricht zu gross"))?;
    w.write_all(&len.to_le_bytes()).await?;
    w.write_all(data).await?;
    w.flush().await
}

pub async fn read_msg<R: AsyncRead + Unpin, T: DeserializeOwned>(r: &mut R) -> std::io::Result<Option<T>> {
    match read_frame(r).await? {
        Some(b) => serde_json::from_slice(&b).map(Some).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        None => Ok(None),
    }
}

pub async fn write_msg<W: AsyncWrite + Unpin, T: Serialize>(w: &mut W, msg: &T) -> std::io::Result<()> {
    let b = serde_json::to_vec(msg).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    write_frame(w, &b).await
}

/// Merkzettel fuer den Native Host: Ist in Velo eine Netzwerkschnittstelle (VPN) gewaehlt?
/// Laeuft Velo nicht, entscheidet er damit, ob der Browser selbst laden darf.
pub mod vpn {
    use std::io::{ErrorKind, Result};
    use std::path::{Path, PathBuf};

    /// Kennung der App aus `tauri.conf.json`, zugleich Name ihres Datenordners
    pub const APP: &str = "com.velo.app";
    /// Gibt es nur, solange eine Schnittstelle gewaehlt ist. Inhalt: ihr Name.
    const FILE: &str = "vpn-gewaehlt.txt";
    /// Velos Datenbank im Datenordner, mit den Einstellungen
    pub const DB: &str = "velo.db";

    /// Datenordner von Velo (mit `VELO_DATA` ueberschreibbar, fuer Tests).
    pub fn data_dir() -> Option<PathBuf> {
        std::env::var_os("VELO_DATA").map(PathBuf::from).or_else(|| Some(dirs::data_dir()?.join(APP)))
    }

    pub fn remember(dir: &Path, interface: Option<&str>) -> Result<()> {
        let file = dir.join(FILE);
        match interface {
            Some(name) if std::fs::read(&file).is_ok_and(|b| b == name.as_bytes()) => Ok(()),
            Some(name) => std::fs::write(file, name),
            None => match std::fs::remove_file(file) {
                Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        }
    }

    /// Name der gewaehlten Schnittstelle. Nicht lesbar heisst: gewaehlt, Name unbekannt (leer).
    /// `None` gilt erst, wenn diese Fassung schon einmal lief: Aeltere schrieben keinen Zettel.
    pub fn chosen(dir: &Path) -> Option<String> {
        match std::fs::read(dir.join(FILE)) {
            Ok(b) => Some(String::from_utf8_lossy(&b).into_owned()),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(_) => Some(String::new()),
        }
    }
}

/// Name der Pipe dieses Benutzers (mit `VELO_PIPE` ueberschreibbar, fuer Tests).
pub fn pipe_name() -> String {
    std::env::var("VELO_PIPE").unwrap_or_else(|_| {
        let user: String = std::env::var("USERNAME")
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        format!(r"\\.\pipe\velo-bridge-{user}")
    })
}

#[cfg(windows)]
pub mod pipe {
    use std::future::Future;
    use std::time::Duration;

    use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

    use serde::Serialize;

    use super::{Envelope, Reply, Request, read_msg, write_msg};

    const ERROR_PIPE_BUSY: i32 = 231;

    /// Nimmt Anfragen an, bis der Task beendet wird. Scheitert sofort, wenn schon
    /// ein anderer Prozess diese Pipe bedient (z. B. eine zweite Velo-Instanz).
    pub async fn serve<F, Fut>(name: &str, handler: F) -> std::io::Result<()>
    where
        F: Fn(Request) -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = Reply> + Send,
    {
        serve_from(name, move |m| handler(m.req)).await
    }

    /// Wie `serve`, mit Absender.
    pub async fn serve_from<F, Fut>(name: &str, handler: F) -> std::io::Result<()>
    where
        F: Fn(Envelope) -> Fut + Clone + Send + Sync + 'static,
        Fut: Future<Output = Reply> + Send,
    {
        let mut server = ServerOptions::new().first_pipe_instance(true).reject_remote_clients(true).create(name)?;
        loop {
            server.connect().await?;
            let mut conn = server;
            server = ServerOptions::new().reject_remote_clients(true).create(name)?;
            let handler = handler.clone();
            tokio::spawn(async move {
                loop {
                    let reply = match read_msg::<_, Envelope>(&mut conn).await {
                        Ok(Some(req)) => handler(req).await,
                        Ok(None) => break,
                        Err(e) => Reply::err(format!("Ungueltige Nachricht: {e}")),
                    };
                    if write_msg(&mut conn, &reply).await.is_err() {
                        break;
                    }
                }
            });
        }
    }

    /// Eine Anfrage senden. `NotFound`, wenn Velo nicht laeuft.
    pub async fn request(name: &str, req: &impl Serialize) -> std::io::Result<Reply> {
        let mut tries = 0;
        let mut client = loop {
            match ClientOptions::new().open(name) {
                Ok(c) => break c,
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && tries < 40 => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(e) => return Err(e),
            }
        };
        write_msg(&mut client, req).await?;
        let reply = tokio::time::timeout(Duration::from_secs(30), read_msg::<_, Reply>(&mut client))
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "Velo antwortet nicht"))??;
        reply.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "Velo hat die Verbindung geschlossen"))
    }
}

/// Anmeldung des Native Hosts bei den Browsern (Registry, nur aktueller Benutzer).
#[cfg(windows)]
pub mod register {
    use std::path::{Path, PathBuf};

    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    pub const HOST: &str = "com.velo.app";
    /// ID der Erweiterung in Chrome/Edge/Opera/Brave (aus dem festen Schluessel im Manifest).
    pub const CHROME_ID: &str = "jajiepaaalpmmgkbiooilbhcipnbppip";
    pub const FIREFOX_ID: &str = "velo@velo.app";

    pub struct Installed {
        pub id: &'static str,
        pub name: &'static str,
        pub exe: PathBuf,
    }

    /// Schluessel, unter dem sich Browser bei Windows anmelden
    pub const CLIENTS: &str = r"Software\Clients\StartMenuInternet";

    /// Installierte Browser, fuer die es die Erweiterung gibt.
    pub fn installed() -> Vec<Installed> {
        installed_at(CLIENTS)
    }

    pub fn installed_at(path: &str) -> Vec<Installed> {
        const KNOWN: [(&str, &str, &[&str]); 6] = [
            ("firefox", "Firefox", &["firefox.exe"]),
            ("chrome", "Chrome", &["chrome.exe"]),
            ("edge", "Edge", &["msedge.exe"]),
            ("brave", "Brave", &["brave.exe"]),
            ("opera", "Opera", &["opera.exe", "launcher.exe"]),
            ("vivaldi", "Vivaldi", &["vivaldi.exe"]),
        ];
        let mut found = Vec::new();
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            let Ok(clients) = RegKey::predef(root).open_subkey(path) else { continue };
            for key in clients.enum_keys().flatten() {
                let command = clients.open_subkey(format!(r"{key}\shell\open\command")).and_then(|k| k.get_value::<String, _>(""));
                let Some(exe) = command.ok().map(|c| program(&c)).filter(|p| p.is_file()) else { continue };
                let file = exe.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
                // So heisst auch das Startprogramm anderer Software
                if file == "launcher.exe" && !key.to_lowercase().contains("opera") {
                    continue;
                }
                if let Some(i) = KNOWN.iter().position(|(_, _, files)| files.contains(&file.as_str())) {
                    found.push((i, exe));
                }
            }
        }
        found.sort_by_key(|(i, _)| *i);
        found.dedup_by_key(|(i, _)| *i);
        found.into_iter().map(|(i, exe)| Installed { id: KNOWN[i].0, name: KNOWN[i].1, exe }).collect()
    }

    /// Programm aus einer Befehlszeile wie `"C:\Program Files\x.exe" --neu`
    fn program(command: &str) -> PathBuf {
        let c = command.trim();
        match c.strip_prefix('"') {
            Some(rest) => rest.split('"').next().unwrap_or_default().into(),
            None => c.into(),
        }
    }

    pub struct Target {
        /// Registry-Pfad unter HKCU, z. B. `Software\Google\Chrome\NativeMessagingHosts`
        pub key: String,
        pub firefox: bool,
    }

    /// Alle unterstuetzten Browser. Opera, Vivaldi und Brave lesen auch den Chrome-Schluessel.
    pub fn browsers() -> Vec<Target> {
        let c = |k: &str| Target { key: format!(r"Software\{k}\NativeMessagingHosts"), firefox: false };
        vec![
            c(r"Google\Chrome"),
            c(r"Microsoft\Edge"),
            c("Chromium"),
            c(r"BraveSoftware\Brave-Browser"),
            Target { key: r"Software\Mozilla\NativeMessagingHosts".into(), firefox: true },
        ]
    }

    /// Schreibt die Host-Manifeste nach `dir` und traegt sie in der Registry ein.
    /// Mehrfach aufrufbar (bei jedem Start, falls Velo verschoben wurde).
    pub fn install(host_exe: &Path, dir: &Path, targets: &[Target]) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let write = |firefox: bool| -> std::io::Result<PathBuf> {
            let mut m = serde_json::json!({
                "name": HOST,
                "description": "Velo Download-Manager",
                "path": host_exe,
                "type": "stdio",
            });
            if firefox {
                m["allowed_extensions"] = serde_json::json!([FIREFOX_ID]);
            } else {
                m["allowed_origins"] = serde_json::json!([format!("chrome-extension://{CHROME_ID}/")]);
            }
            let p = dir.join(if firefox { "native-host.firefox.json" } else { "native-host.chrome.json" });
            std::fs::write(&p, serde_json::to_vec_pretty(&m)?)?;
            Ok(p)
        };
        let (chrome, firefox) = (write(false)?, write(true)?);
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for t in targets {
            let (key, _) = hkcu.create_subkey(format!(r"{}\{HOST}", t.key))?;
            let p = if t.firefox { &firefox } else { &chrome };
            key.set_value("", &p.to_string_lossy().as_ref())?;
        }
        Ok(())
    }

    pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    /// Mit Windows starten (minimiert in den Tray).
    pub fn set_autostart(on: bool, exe: &Path) -> std::io::Result<()> {
        set_autostart_at(RUN_KEY, on, exe)
    }

    pub fn set_autostart_at(key: &str, on: bool, exe: &Path) -> std::io::Result<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (k, _) = hkcu.create_subkey(key)?;
        if on {
            k.set_value("Velo", &format!("\"{}\" --minimized", exe.display()))
        } else {
            match k.delete_value("Velo") {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        }
    }

    pub fn autostart_enabled_at(key: &str) -> std::io::Result<bool> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        match hkcu.open_subkey(key) {
            Ok(k) => Ok(k.get_value::<String, _>("Velo").is_ok()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn uninstall(targets: &[Target]) -> std::io::Result<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for t in targets {
            match hkcu.delete_subkey_all(format!(r"{}\{HOST}", t.key)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
}
