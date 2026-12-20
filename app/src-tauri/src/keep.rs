//! „Ersetzen“ im Browser: Firefox loescht die alte Datei, sobald die Erweiterung seinen Download
//! abbricht. Velo legt sie deshalb vorher kurz zur Seite und danach wieder zurueck.

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

/// Kommt die Uebergabe nicht mehr, liegt die Datei nach dieser Zeit wieder an ihrem Platz.
pub const LIMIT: Duration = Duration::from_secs(30);

fn aside(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(".velo-alt");
    p.into()
}

fn has_content(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}

/// Liefert `true`, wenn dort schon vor `since` eine Datei mit Inhalt lag. Leere sind Platzhalter
/// des Browsers, juengere hat er gerade selbst fertig geladen.
pub fn put_aside(path: &Path, since: u64) -> bool {
    let safe = aside(path);
    let older = || {
        let changed = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        changed.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).is_some_and(|t| t.as_millis() < u128::from(since))
    };
    path.is_absolute() && has_content(path) && older() && std::fs::symlink_metadata(&safe).is_err() && std::fs::rename(path, &safe).is_ok()
}

pub fn put_back(path: &Path) {
    let safe = aside(path);
    if !has_content(&safe) {
        return;
    }
    if has_content(path) {
        // Der Browser war schneller fertig und hat selbst ersetzt
        let _ = std::fs::remove_file(&safe);
    } else {
        // Ersetzt auch einen leeren Platzhalter
        let _ = std::fs::rename(&safe, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LATER: u64 = u64::MAX;

    #[test]
    fn alte_datei_ueberlebt_den_abbruch_im_browser() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.part23.rar");
        assert!(!put_aside(&p, LATER), "nichts da");
        std::fs::write(&p, "").unwrap();
        assert!(!put_aside(&p, LATER), "nur ein Platzhalter");
        std::fs::write(&p, "alt").unwrap();
        assert!(!put_aside(&p, 1), "gerade erst vom Browser geladen");
        assert!(put_aside(&p, LATER) && !p.exists());
        put_back(&p);
        assert_eq!(std::fs::read(&p).unwrap(), b"alt");
        put_back(&p); // spaeter Zeitablauf: nichts mehr zu tun
        assert_eq!(std::fs::read(&p).unwrap(), b"alt");

        // Der Browser hat inzwischen selbst ersetzt
        assert!(put_aside(&p, LATER));
        std::fs::write(&p, "neu").unwrap();
        put_back(&p);
        assert_eq!(std::fs::read(&p).unwrap(), b"neu");
        assert!(!aside(&p).exists());
        assert!(!put_aside(Path::new("a.rar"), LATER), "nur vollstaendige Pfade");
    }
}
