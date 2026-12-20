//! Zwischenordner beim Entpacken. Beim Beenden bleibt zum Loeschen oft keine Zeit, dann holt es
//! der naechste Start nach.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread::JoinHandle;

use velo_core::Manager;

use crate::err;

const KEY: &str = "entpacken-reste";
pub const PREFIX: &str = ".velo-entpacken-";

/// Aendert die vermerkten Ordner und liefert sie. Nie zwei Aenderungen zugleich.
fn edit(mgr: &Manager, change: impl FnOnce(&mut Vec<PathBuf>)) -> Vec<PathBuf> {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap();
    let old = mgr.note(KEY).unwrap_or_default();
    let mut all: Vec<PathBuf> = old.as_deref().and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    change(&mut all);
    let new = if all.is_empty() { Ok(None) } else { serde_json::to_string(&all).map(Some).map_err(err) };
    let saved = new.and_then(|new| if new == old { Ok(()) } else { mgr.set_note(KEY, new.as_deref()).map_err(err) });
    if let Err(e) = saved {
        crate::logbook::error("Entpacken", format!("Zwischenordner lassen sich nicht vermerken: {e}"));
    }
    all
}

/// Vor dem Entpacken: Dieser Ordner muss wieder weg, auch wenn Velo vorher endet.
pub fn remember(mgr: &Manager, dir: &Path) {
    edit(mgr, |all| all.push(dir.into()));
}

/// Ist der Ordner weg, loescht ihn notfalls mit Inhalt. Nie etwas anderes als Zwischenordner.
fn gone(dir: &Path) -> bool {
    let own = dir.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(PREFIX));
    match dir.symlink_metadata() {
        Ok(m) if own && m.is_dir() => std::fs::remove_dir_all(dir).is_ok(),
        Ok(_) => true,
        // Ohne das Laufwerk laesst sich nichts sagen
        Err(e) => e.kind() == ErrorKind::NotFound && dir.ancestors().last().is_some_and(Path::is_dir),
    }
}

/// `false`: Der Ordner laesst sich gerade nicht loeschen. Er bleibt fuer den naechsten Start vermerkt.
pub fn remove(mgr: &Manager, dir: &Path) -> bool {
    let gone = gone(dir);
    if gone {
        edit(mgr, |all| all.retain(|d| d != dir));
    }
    gone
}

/// Beim Start. Was zu loeschen ist, steht fest, bevor der Nutzer wieder entpacken kann. Das Loeschen
/// selbst kann dauern.
pub fn clean_up(mgr: &Manager) -> JoinHandle<()> {
    let (mgr, all) = (mgr.clone(), edit(mgr, |_| {}));
    std::thread::spawn(move || {
        for _ in all.iter().filter(|d| !remove(&mgr, d)) {
            crate::logbook::error("Entpacken", "Zwischenordner laesst sich nicht loeschen");
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manager() -> Manager {
        let store = velo_store::Store::open_in_memory().unwrap();
        Manager::with_store(store, velo_core::Settings::new("C:/dl".into())).unwrap()
    }

    /// Halb entpackter Ordner mit diesem Namen
    fn half(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::create_dir_all(path.join("inhalt").join("tief")).unwrap();
        std::fs::write(path.join("inhalt").join("tief").join("a.bin"), "x").unwrap();
        path
    }

    #[test]
    fn der_naechste_start_loescht_was_beim_beenden_liegen_blieb() {
        let (dir, m) = (tempfile::tempdir().unwrap(), manager());
        let mine = half(dir.path(), ".velo-entpacken-a1");
        let other = half(dir.path(), ".velo-entpacken-fremd");
        remember(&m, &mine);
        assert!(m.note(KEY).unwrap().is_some_and(|n| n.contains(".velo-entpacken-a1")));
        clean_up(&m).join().unwrap();
        assert!(!mine.exists() && other.exists(), "nur der eigene Ordner");
        assert_eq!(m.note(KEY).unwrap(), None);
    }

    #[cfg(windows)]
    #[test]
    fn was_sich_nicht_loeschen_laesst_bleibt_vermerkt() {
        use std::os::windows::fs::OpenOptionsExt;
        let (dir, m) = (tempfile::tempdir().unwrap(), manager());
        let mine = half(dir.path(), ".velo-entpacken-b2");
        remember(&m, &mine);
        let locked = std::fs::OpenOptions::new().read(true).share_mode(0).open(mine.join("inhalt").join("tief").join("a.bin")).unwrap();
        assert!(!remove(&m, &mine), "eine Datei ist noch in Benutzung");
        clean_up(&m).join().unwrap();
        assert!(mine.exists() && m.note(KEY).unwrap().is_some());
        drop(locked);
        assert!(remove(&m, &mine) && !mine.exists());
        assert_eq!(m.note(KEY).unwrap(), None);
    }

    #[test]
    fn loescht_nie_etwas_anderes_als_zwischenordner() {
        let (dir, m) = (tempfile::tempdir().unwrap(), manager());
        let film = half(dir.path(), "Film.rar.entpackt");
        let file = dir.path().join(".velo-entpacken-datei");
        std::fs::write(&file, "x").unwrap();
        for path in [&film, &file, &dir.path().join(".velo-entpacken-weg")] {
            remember(&m, path);
        }
        assert!(m.note(KEY).unwrap().is_some());
        clean_up(&m).join().unwrap();
        assert!(film.exists() && file.exists());
        assert_eq!(m.note(KEY).unwrap(), None, "hier ist nichts mehr zu tun");
        m.set_note(KEY, Some("unsinn")).unwrap();
        clean_up(&m).join().unwrap();
    }

    /// Nicht angeschlossene Platte: Der Rest liegt dort noch
    #[cfg(windows)]
    #[test]
    fn fehlendes_laufwerk_wird_nicht_vergessen() {
        let Some(letter) = ('D'..='Z').rev().find(|l| !Path::new(&format!("{l}:\\")).exists()) else { return };
        let m = manager();
        let far = PathBuf::from(format!("{letter}:\\dl\\.velo-entpacken-c3"));
        remember(&m, &far);
        assert!(!remove(&m, &far));
        assert!(m.note(KEY).unwrap().is_some());
    }
}
