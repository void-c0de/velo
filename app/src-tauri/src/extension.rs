//! Browser-Erweiterung anbieten: Welche Browser gibt es, hat sich die Erweiterung schon gemeldet,
//! und wo liegen die mitgelieferten Dateien? Velo installiert nie etwas von selbst.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use tauri::{Emitter as _, Manager as _};
use velo_bridge::Client;
use velo_core::Manager;

use crate::waiting::{blocking, net_guard};
use crate::{AppState, Res, err, logbook};

const KEY: &str = "erweiterung";
/// Ordner neben dem Programm, den der Installer mitbringt (siehe tools/build_release.py)
const FOLDER: &str = "erweiterung";
/// So oft wird ein bekannter Kontakt hoechstens neu gespeichert
const REFRESH: i64 = 3600;
const IDS: [&str; 7] = ["firefox", "chrome", "edge", "brave", "opera", "vivaldi", "chromium"];

/// Letzte Meldung der Erweiterung
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Contact {
    at: i64,
    #[serde(default)]
    version: Option<String>,
}

/// Kennung des Browsers oder nur seiner Familie. Leer: von einem aelteren Host.
type Contacts = BTreeMap<String, Contact>;

/// Traegt eine Meldung ein. Liefert, ob sich das Speichern lohnt.
fn note(contacts: &mut Contacts, from: Option<&Client>, now: i64) -> bool {
    let id = from.and_then(|f| f.browser.as_deref()).filter(|b| IDS.contains(b)).unwrap_or_default();
    let version = from.and_then(|f| f.version.as_deref()).and_then(|v| semver::Version::parse(v).ok()).map(|v| v.to_string());
    let old = contacts.get(id);
    let version = version.or_else(|| old.and_then(|c| c.version.clone()));
    if old.is_some_and(|c| c.version == version && (0..REFRESH).contains(&(now - c.at))) {
        return false;
    }
    contacts.insert(id.into(), Contact { at: now, version });
    true
}

fn load(mgr: &Manager) -> Contacts {
    mgr.note(KEY).ok().flatten().and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

/// Die Erweiterung hat sich gemeldet. Haelt die Antwort an den Browser nicht auf.
pub fn heard(app: &tauri::AppHandle, mgr: &Manager, from: Option<Client>) {
    static KNOWN: Mutex<Option<Contacts>> = Mutex::new(None);
    let (app, mgr) = (app.clone(), mgr.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let now = UNIX_EPOCH.elapsed().unwrap_or_default().as_secs() as i64;
        let mut known = KNOWN.lock().unwrap();
        let contacts = known.get_or_insert_with(|| load(&mgr));
        if !note(contacts, from.as_ref(), now) {
            return;
        }
        let saved = serde_json::to_string(contacts).map_err(err).and_then(|j| mgr.set_note(KEY, Some(&j)).map_err(err));
        drop(known);
        if let Err(e) = saved {
            logbook::error("Browser", e);
        }
        let _ = app.emit("velo://extension", ());
    });
}

/// Mitgelieferte Dateien. Im Entwicklungsbuild fehlen sie.
#[derive(Debug, Default, PartialEq)]
struct Bundled {
    xpi: Option<PathBuf>,
    folder: Option<PathBuf>,
    version: Option<String>,
}

/// `velo-<Fassung von Velo>.xpi`, bis 0.5.1 `velo.xpi`. Aeltere bleiben liegen, wenn sie beim Update gesperrt waren.
fn newest_xpi(dir: &Path) -> Option<PathBuf> {
    let version = |p: &PathBuf| match p.file_name()?.to_str()?.strip_prefix("velo")?.strip_suffix(".xpi")? {
        "" => Some(semver::Version::new(0, 0, 0)),
        v => semver::Version::parse(v.strip_prefix('-')?).ok(),
    };
    let files = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path());
    files.filter_map(|p| Some((version(&p)?, p))).max().map(|(_, p)| p)
}

fn bundled(resources: &Path) -> Bundled {
    let dir = resources.join(FOLDER);
    let folder = dir.join("chromium");
    let version = std::fs::read(folder.join("manifest.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|m| m["version"].as_str().map(str::to_string));
    Bundled {
        xpi: newest_xpi(&dir),
        folder: Some(folder).filter(|_| version.is_some()),
        version,
    }
}

fn find_bundled(app: &tauri::AppHandle) -> Bundled {
    app.path().resource_dir().map(|d| bundled(&plain(&d))).unwrap_or_default()
}

/// Ohne `\\?\`: So einen Pfad nehmen Firefox und die Ordnerauswahl nicht
fn plain(path: &Path) -> PathBuf {
    path.to_str().and_then(|p| p.strip_prefix(r"\\?\")).filter(|p| !p.starts_with("UNC")).map_or_else(|| path.into(), Into::into)
}

#[derive(Debug, PartialEq, serde::Serialize)]
pub struct BrowserView {
    id: &'static str,
    name: &'static str,
    seen: Option<Contact>,
    /// Velo bringt eine neuere Fassung mit
    outdated: bool,
}

#[derive(serde::Serialize)]
pub struct Status {
    browsers: Vec<BrowserView>,
    /// Hat sich die Erweiterung ueberhaupt schon einmal gemeldet?
    connected: bool,
    firefox_file: bool,
    folder: Option<String>,
}

fn views(installed: &[(&'static str, &'static str)], contacts: &Contacts, version: Option<&str>) -> Vec<BrowserView> {
    let mut chromium = installed.iter().filter(|(id, _)| *id != "firefox");
    // Nur die Familie bekannt: eindeutig, wenn es bloss einen solchen Browser gibt
    let only = match (chromium.next(), chromium.next()) {
        (Some((id, _)), None) => Some(*id),
        _ => None,
    };
    let parse = |v: Option<&str>| v.and_then(|v| semver::Version::parse(v).ok());
    let view = |&(id, name): &(&'static str, &'static str)| {
        let seen = contacts.get(id).or_else(|| contacts.get("chromium").filter(|_| only == Some(id))).cloned();
        let has = parse(seen.as_ref().and_then(|c| c.version.as_deref()));
        BrowserView { id, name, outdated: has.zip(parse(version)).is_some_and(|(has, new)| has < new), seen }
    };
    installed.iter().map(view).collect()
}

#[cfg(windows)]
fn installed() -> Vec<(&'static str, &'static str)> {
    velo_bridge::register::installed().into_iter().map(|b| (b.id, b.name)).collect()
}

#[cfg(not(windows))]
fn installed() -> Vec<(&'static str, &'static str)> {
    Vec::new()
}

#[tauri::command]
pub async fn extension_status(app: tauri::AppHandle, s: tauri::State<'_, AppState>) -> Res<Status> {
    let mgr = s.mgr.clone();
    blocking(move || {
        let (contacts, files) = (load(&mgr), find_bundled(&app));
        Status {
            browsers: views(&installed(), &contacts, files.version.as_deref()),
            connected: !contacts.is_empty(),
            firefox_file: files.xpi.is_some(),
            folder: files.folder.map(|p| p.to_string_lossy().into_owned()),
        }
    })
    .await
}

/// Oeffnet die mitgelieferte Datei mit Firefox. Der fragt selbst, ob er sie installieren soll.
#[tauri::command]
pub async fn open_in_firefox(app: tauri::AppHandle, s: tauri::State<'_, AppState>) -> Res<()> {
    net_guard(&s.mgr).await?;
    blocking(move || {
        let xpi = find_bundled(&app).xpi.ok_or("Die Datei für Firefox fehlt. Bitte Velo neu installieren.")?;
        start_firefox(&xpi)
    })
    .await?
}

#[cfg(windows)]
fn start_firefox(xpi: &Path) -> Res<()> {
    let firefox = velo_bridge::register::installed().into_iter().find(|b| b.id == "firefox");
    let firefox = firefox.ok_or("Velo findet Firefox nicht.")?;
    let started = std::process::Command::new(firefox.exe).arg(xpi).spawn();
    started.map(|_| ()).map_err(|e| format!("Firefox lässt sich nicht starten: {e}"))
}

#[cfg(not(windows))]
fn start_firefox(_: &Path) -> Res<()> {
    Err("Nur unter Windows verfügbar".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(browser: &str, version: Option<&str>) -> Client {
        Client { browser: Some(browser.into()), version: version.map(Into::into) }
    }

    #[test]
    fn speichert_kontakte_sparsam() {
        let mut c = Contacts::new();
        assert!(note(&mut c, Some(&from("firefox", None)), 100));
        assert!(!note(&mut c, Some(&from("firefox", None)), 200), "gerade erst gemeldet");
        assert!(note(&mut c, Some(&from("firefox", Some("0.2.4"))), 201), "neue Angabe");
        assert!(!note(&mut c, Some(&from("firefox", None)), 300), "Fassung bleibt bekannt");
        assert!(note(&mut c, Some(&from("firefox", None)), 201 + REFRESH));
        assert!(note(&mut c, Some(&from("firefox", None)), 50), "Uhr zurueckgestellt");
        assert_eq!(c["firefox"], Contact { at: 50, version: Some("0.2.4".into()) });
        // Aelterer Host und Unfug: zaehlt als Kontakt, aber ohne Browser
        assert!(note(&mut c, None, 100));
        assert!(!note(&mut c, Some(&from("<b>x</b>", Some("<i>"))), 100));
        assert_eq!(c.len(), 2);
        assert_eq!(c[""].version, None);
    }

    #[test]
    fn ordnet_kontakte_den_browsern_zu() {
        let (ff, chrome, edge) = (("firefox", "Firefox"), ("chrome", "Chrome"), ("edge", "Edge"));
        let mut c = Contacts::new();
        note(&mut c, Some(&from("chromium", None)), 1);
        let seen = |list: &[(&'static str, &'static str)], c: &Contacts| -> Vec<bool> { views(list, c, None).iter().map(|v| v.seen.is_some()).collect() };
        assert_eq!(seen(&[ff, edge], &c), [false, true]);
        assert_eq!(seen(&[ff, chrome, edge], &c), [false, false, false], "welcher von beiden?");
        note(&mut c, Some(&from("edge", Some("0.2.4"))), 1);
        assert_eq!(seen(&[ff, chrome, edge], &c), [false, false, true]);
        let outdated = |v| views(&[edge], &c, v)[0].outdated;
        assert_eq!([outdated(None), outdated(Some("0.2.4")), outdated(Some("0.10.0"))], [false, false, true]);
    }

    #[test]
    fn mitgelieferte_dateien() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(bundled(dir.path()), Bundled::default(), "Entwicklungsbuild");
        let files = dir.path().join(FOLDER);
        std::fs::create_dir_all(files.join("chromium")).unwrap();
        assert_eq!(bundled(dir.path()), Bundled::default());
        std::fs::write(files.join("velo.xpi"), b"x").unwrap();
        std::fs::write(files.join("chromium").join("manifest.json"), br#"{"version":"0.2.4"}"#).unwrap();
        let b = bundled(dir.path());
        assert_eq!((b.xpi, b.folder.is_some(), b.version.as_deref()), (Some(files.join("velo.xpi")), true, Some("0.2.4")));
        // Eine alte liess sich beim Update nicht loeschen: es gilt die neueste
        for name in ["velo-0.5.10.xpi", "velo-0.5.9.xpi", "velo-99.txt", "velo-x.xpi"] {
            std::fs::write(files.join(name), b"x").unwrap();
        }
        assert_eq!(bundled(dir.path()).xpi, Some(files.join("velo-0.5.10.xpi")));
        assert_eq!(plain(Path::new(r"\\?\C:\Velo")), Path::new(r"C:\Velo"));
        assert_eq!(plain(Path::new(r"C:\Velo")), Path::new(r"C:\Velo"));
    }
}
