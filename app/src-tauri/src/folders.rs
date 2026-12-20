//! Ordner: Speicherort pruefen, oeffnen, Zielordner eines Downloads.

use std::path::{Path, PathBuf};
use std::time::Duration;

use velo_core::{Manager, NetStatus, Settings};

use crate::waiting::blocking;
use crate::{AppState, Res, err};

/// Zielordner: der Ordner des Browsers, sonst der von Velo. Dazu ein Unterordner mit dem
/// Paketnamen aus dem LinkGrabber. `None`: Vorgabe aus den Einstellungen.
pub fn package_dir(mgr: &Manager, folder: Option<String>, browser: Option<String>) -> Option<PathBuf> {
    let base = browser.map(PathBuf::from).filter(|d| d.is_absolute() && d.is_dir());
    let sub = folder.map(|f| velo_engine::filename::sanitize(&f)).filter(|f| !f.is_empty());
    match sub {
        Some(f) => Some(base.unwrap_or_else(|| mgr.settings().download_dir).join(f)),
        None => base,
    }
}

/// Wie `package_dir`, aber mit dem Ordner, den der Nutzer im LinkGrabber gewaehlt hat. Fehlt der,
/// ist das ein Fehler: Nie still woanders speichern.
pub fn wanted_dir(mgr: &Manager, folder: Option<String>, chosen: Option<String>, browser: Option<String>) -> Res<Option<PathBuf>> {
    match &chosen {
        Some(d) if !Path::new(d).is_absolute() || !Path::new(d).is_dir() => Err(format!("Ordner nicht gefunden: {}", Path::new(d).display())),
        _ => Ok(package_dir(mgr, folder, chosen.or(browser))),
    }
}

#[derive(serde::Deserialize)]
pub struct Target {
    folder: Option<String>,
    filename: String,
}

/// Groessen der Dateien, die dort schon liegen, `null` fuer freie Ziele.
#[tauri::command]
pub async fn existing_targets(s: tauri::State<'_, AppState>, targets: Vec<Target>, dir: Option<String>) -> Res<Vec<Option<u64>>> {
    let m = s.mgr.clone();
    blocking(move || existing(&m, targets, dir.as_deref())).await?
}

fn existing(mgr: &Manager, targets: Vec<Target>, dir: Option<&str>) -> Res<Vec<Option<u64>>> {
    let own = dir.map_or_else(|| mgr.settings().download_dir, PathBuf::from);
    let path = |t: Target| {
        package_dir(mgr, t.folder, dir.map(Into::into)).unwrap_or_else(|| own.clone()).join(velo_engine::filename::sanitize(&t.filename))
    };
    mgr.existing_files(&targets.into_iter().map(path).collect::<Vec<_>>()).map_err(err)
}

/// Legt den Ordner bei Bedarf an und probiert aus, ob Velo dort schreiben darf.
fn writable_dir(dir: &Path) -> Res<()> {
    if dir.as_os_str().is_empty() {
        return Err("Bitte einen Ordner für die Downloads angeben.".into());
    }
    if !dir.is_absolute() {
        return Err(r"Bitte den vollständigen Ordner angeben, zum Beispiel D:\Downloads.".into());
    }
    if dir.is_file() {
        return Err(format!("„{}“ ist eine Datei, kein Ordner.", dir.display()));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("Der Ordner „{}“ lässt sich nicht anlegen: {e}", dir.display()))?;
    tempfile::Builder::new()
        .prefix(".velo-")
        .tempfile_in(dir)
        .and_then(tempfile::NamedTempFile::close)
        .map_err(|e| format!("In „{}“ darf Velo nicht schreiben: {e}", dir.display()))
}

/// So lange darf der Ordner brauchen (Netzlaufwerk, schlafende Platte).
const DIR_LIMIT: Duration = Duration::from_secs(15);

/// Hinterlegt fuer den Native Host, ob eine Schnittstelle gewaehlt ist (siehe `velo_bridge::vpn`).
pub fn note_vpn(data: &Path, interface: Option<&str>) -> Res<()> {
    velo_bridge::vpn::remember(data, interface)
        .map_err(|e| format!("Die VPN-Sperre für den Browser lässt sich nicht speichern: {e}"))
}

/// Prueft, speichert und wendet erst danach an. Ein unveraenderter Speicherort wird nicht
/// geprueft: Auch bei abgezogener Platte muss sich der Rest umstellen lassen.
/// `data`: Datenordner von Velo.
pub async fn save_settings(mgr: &Manager, data: &Path, mut settings: Settings, apply: impl FnOnce(&Settings)) -> Res<NetStatus> {
    if settings.download_dir != mgr.settings().download_dir {
        settings.download_dir = settings.download_dir.to_string_lossy().trim().into();
        let dir = settings.download_dir.clone();
        tokio::time::timeout(DIR_LIMIT, blocking(move || writable_dir(&dir)))
            .await
            .map_err(|_| "Der Ordner antwortet nicht. Ist das Laufwerk verbunden?".to_string())???;
    }
    // Die Sperre gilt vor der Wahl und endet erst nach dem Abwaehlen
    if settings.interface.is_some() {
        note_vpn(data, settings.interface.as_deref())?;
    }
    let saved = mgr.set_settings(settings.clone()).await.map_err(err);
    if let Err(e) = note_vpn(data, mgr.settings().interface.as_deref()) {
        crate::logbook::error("VPN", e);
    }
    saved?;
    apply(&settings);
    Ok(mgr.net_status())
}

/// Pfad zum Oeffnen eines vorhandenen Ordners. Der Trenner am Ende sorgt dafuer, dass Windows
/// nie eine gleichnamige Datei startet (Ordner „Spiel“ neben „Spiel.exe“).
pub fn existing_dir(dir: &Path) -> Res<PathBuf> {
    if dir.is_absolute() && dir.is_dir() {
        Ok(dir.join(""))
    } else {
        Err(format!("Ordner nicht gefunden: {}", dir.display()))
    }
}

/// Naechster vorhandener Ordner ueber einer Datei.
pub fn nearest_dir(file: &Path) -> Res<PathBuf> {
    file.ancestors()
        .skip(1)
        .find_map(|d| existing_dir(d).ok())
        .ok_or_else(|| format!("Ordner nicht gefunden: {}", file.display()))
}

pub fn existing_file(file: &Path) -> Res<()> {
    if file.is_file() { Ok(()) } else { Err("Datei nicht mehr da".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        mgr: Manager,
        dir: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            for d in ["velo", "firefox"] {
                std::fs::create_dir(dir.path().join(d)).unwrap();
            }
            std::fs::write(dir.path().join("datei.txt"), b"x").unwrap();
            let mgr = {
                let s = Settings { autostart: true, ..Settings::new(dir.path().join("velo")) };
                Manager::open(&dir.path().join("velo.db"), s).unwrap()
            };
            Self { mgr, dir }
        }

        async fn save(&self, s: Settings, apply: impl FnOnce(&Settings)) -> Res<NetStatus> {
            save_settings(&self.mgr, self.dir.path(), s, apply).await
        }

        fn path(&self, sub: &str) -> PathBuf {
            self.dir.path().join(sub)
        }

        fn package(&self, folder: Option<&str>, browser: Option<PathBuf>) -> Option<PathBuf> {
            package_dir(&self.mgr, folder.map(Into::into), browser.map(|b| b.to_string_lossy().into_owned()))
        }
    }

    #[test]
    fn vorhandene_dateien_auch_im_paketordner() {
        let f = Fixture::new();
        std::fs::create_dir(f.path("velo").join("Paket")).unwrap();
        std::fs::write(f.path("velo").join("a.zip"), b"123").unwrap();
        std::fs::write(f.path("velo").join("Paket").join("a_b.zip"), b"12345").unwrap();
        let target = |folder: Option<&str>, name: &str| Target { folder: folder.map(Into::into), filename: name.into() };
        let found = existing(&f.mgr, vec![
            target(None, "a.zip"),
            target(Some("Paket"), "a.zip"),
            // Unerlaubte Zeichen wie beim Anlegen ersetzt
            target(Some("Paket"), "a?b.zip"),
            target(None, ""),
        ], None);
        assert_eq!(found, Ok(vec![Some(3), None, Some(5), None]));
    }

    #[test]
    fn gewaehlter_ordner_gilt_oder_meldet_einen_fehler() {
        let f = Fixture::new();
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let (filme, browser) = (f.path("Filme"), f.path("Browser"));
        std::fs::create_dir(&filme).unwrap();
        std::fs::create_dir(&browser).unwrap();
        std::fs::write(filme.join("a.zip"), b"1234").unwrap();
        // Geht dem Ordner des Browsers vor, der Paketordner liegt darunter
        let dir = wanted_dir(&f.mgr, Some("Paket".into()), Some(text(&filme)), Some(text(&browser)));
        assert_eq!(dir, Ok(Some(filme.join("Paket"))));
        assert_eq!(wanted_dir(&f.mgr, None, None, Some(text(&browser))), Ok(Some(browser.clone())));
        // Nie still woanders speichern
        for weg in [text(&f.path("gibt es nicht")), "Filme".into()] {
            let r = wanted_dir(&f.mgr, None, Some(weg.clone()), Some(text(&browser)));
            assert_eq!(r, Err(format!("Ordner nicht gefunden: {weg}")));
        }
        let da = vec![Target { folder: None, filename: "a.zip".into() }];
        assert_eq!(existing(&f.mgr, da, Some(&text(&filme))), Ok(vec![Some(4)]));
    }

    #[test]
    fn ordner_aus_firefox_wird_uebernommen() {
        let f = Fixture::new();
        assert_eq!(f.package(None, Some(f.path("firefox"))), Some(f.path("firefox")));
        assert_eq!(f.package(Some("Paket"), Some(f.path("firefox"))), Some(f.path("firefox").join("Paket")));
    }

    #[test]
    fn unbrauchbarer_ordner_aus_firefox_faellt_auf_velos_ordner_zurueck() {
        let f = Fixture::new();
        for bad in [PathBuf::new(), "firefox".into(), r"..\firefox".into(), f.path("fehlt"), f.path("datei.txt")] {
            assert_eq!(f.package(None, Some(bad.clone())), None, "{bad:?}");
            assert_eq!(f.package(Some("Paket"), Some(bad.clone())), Some(f.path("velo").join("Paket")), "{bad:?}");
        }
        assert_eq!(f.package(None, None), None);
    }

    #[test]
    fn paketname_fuehrt_nie_aus_dem_ordner_heraus() {
        let f = Fixture::new();
        for name in [r"..\..\weg", "../weg", r"C:\Windows", r"\\server\share", "..", "a/b"] {
            for base in ["velo", "firefox"] {
                let browser = (base == "firefox").then(|| f.path(base));
                if let Some(d) = f.package(Some(name), browser).filter(|d| *d != f.path(base)) {
                    assert_eq!(d.parent(), Some(f.path(base).as_path()), "{name}");
                    assert!(matches!(d.components().next_back(), Some(std::path::Component::Normal(_))), "{name}");
                }
            }
        }
    }

    #[test]
    fn speicherort_muss_voll_angegeben_und_beschreibbar_sein() {
        let f = Fixture::new();
        for bad in [PathBuf::new(), "Downloads".into(), r"C:Downloads".into(), f.path("datei.txt"), f.path("datei.txt").join("x")] {
            assert!(!writable_dir(&bad).expect_err(&format!("{bad:?}")).is_empty());
        }
        let new = f.path("neu").join("tief");
        writable_dir(&new).unwrap();
        assert_eq!(std::fs::read_dir(&new).unwrap().count(), 0, "keine Reste vom Ausprobieren");
    }

    #[tokio::test]
    async fn abgelehnte_einstellungen_aendern_nichts() {
        let f = Fixture::new();
        let s = Settings { download_dir: "Downloads".into(), autostart: false, ..f.mgr.settings() };
        assert!(f.save(s, |_| panic!("nicht anwenden")).await.is_err());
        assert_eq!(f.mgr.settings().download_dir, f.path("velo"));
        assert!(f.mgr.settings().autostart);
    }

    #[tokio::test]
    async fn gute_einstellungen_werden_erst_gespeichert_dann_angewendet() {
        let f = Fixture::new();
        let padded = format!(" {} ", f.path("neu").display());
        let s = Settings { download_dir: padded.into(), autostart: false, ..f.mgr.settings() };
        let mut applied = false;
        f.save(s, |s| {
            assert!(!f.mgr.settings().autostart, "schon gespeichert");
            assert!(!s.autostart);
            applied = true;
        })
        .await
        .unwrap();
        assert!(applied);
        assert_eq!(f.mgr.settings().download_dir, f.path("neu"));
    }

    /// Laeuft Velo nicht, entscheidet der Native Host nach diesem Merkzettel.
    #[tokio::test]
    async fn vpn_wahl_wird_fuer_den_native_host_hinterlegt() {
        use velo_bridge::vpn::chosen;
        let f = Fixture::new();
        let with = |name: Option<&str>| Settings { interface: name.map(Into::into), ..f.mgr.settings() };
        f.save(with(None), |_| ()).await.unwrap();
        assert_eq!(chosen(f.dir.path()), None);
        for name in ["vpn0", "vpn1"] {
            f.save(with(Some(name)), |_| ()).await.unwrap();
            assert_eq!(chosen(f.dir.path()).as_deref(), Some(name));
        }
        // Abgelehnte Einstellungen aendern auch den Merkzettel nicht
        let bad = Settings { download_dir: "Downloads".into(), ..with(None) };
        assert!(f.save(bad, |_| ()).await.is_err());
        assert_eq!(chosen(f.dir.path()).as_deref(), Some("vpn1"));
        f.save(with(None), |_| ()).await.unwrap();
        assert_eq!(chosen(f.dir.path()), None);
    }

    /// Ohne Merkzettel waere der Browser spaeter ungeschuetzt: dann lieber melden als still waehlen.
    #[tokio::test]
    async fn ohne_merkzettel_keine_vpn_wahl() {
        let f = Fixture::new();
        let s = Settings { interface: Some("vpn0".into()), ..f.mgr.settings() };
        assert!(save_settings(&f.mgr, &f.path("fehlt"), s, |_| panic!("nicht anwenden")).await.is_err());
        assert_eq!(f.mgr.settings().interface, None);
    }

    /// Externe Platte abgezogen: Das Tempo muss sich trotzdem umstellen lassen.
    #[tokio::test]
    async fn fehlender_alter_ordner_sperrt_andere_einstellungen_nicht() {
        let f = Fixture::new();
        std::fs::remove_dir(f.path("velo")).unwrap();
        std::fs::write(f.path("velo"), b"x").unwrap();
        let s = Settings { max_parallel: 2, ..f.mgr.settings() };
        f.save(s, |_| ()).await.unwrap();
        assert_eq!(f.mgr.settings().max_parallel, 2);
    }

    #[test]
    fn oeffnet_nur_vorhandene_ordner() {
        let f = Fixture::new();
        for bad in [PathBuf::new(), "firefox".into(), f.path("fehlt"), f.path("datei.txt")] {
            assert!(existing_dir(&bad).is_err(), "{bad:?}");
        }
        let ok = existing_dir(&f.path("firefox")).unwrap();
        assert_eq!(ok, f.path("firefox"));
        assert!(ok.to_string_lossy().ends_with(std::path::MAIN_SEPARATOR));
    }

    #[test]
    fn fehlende_datei_fuehrt_zum_naechsten_vorhandenen_ordner() {
        let f = Fixture::new();
        assert_eq!(nearest_dir(&f.path("firefox").join("weg.zip")).unwrap(), f.path("firefox"));
        assert_eq!(nearest_dir(&f.path("firefox").join("a").join("b").join("weg.zip")).unwrap(), f.path("firefox"));
        assert!(nearest_dir(Path::new("weg.zip")).is_err());
        assert!(existing_file(&f.path("datei.txt")).is_ok());
        assert_eq!(existing_file(&f.path("weg.zip")), Err("Datei nicht mehr da".into()));
    }
}
