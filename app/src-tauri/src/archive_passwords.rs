//! Gemerkte Archivpasswoerter. Sie liegen in der Windows-Anmeldeinformationsverwaltung,
//! nie in der Datenbank oder einer Datei. Zuletzt benutzte stehen oben.

use crate::Res;

/// Je Passwort ein eigener Eintrag, weil Windows die Groesse pro Eintrag begrenzt.
const MAX: usize = 20;
const VAULT_ERROR: &str = "Das Passwort konnte nicht in der Windows-Anmeldeinformationsverwaltung gespeichert werden.";

trait Vault {
    fn get(&self, slot: usize) -> Res<Option<String>>;
    /// `None` loescht den Eintrag.
    fn set(&self, slot: usize, value: Option<&str>) -> Res<()>;
}

fn load(v: &impl Vault) -> Res<Vec<String>> {
    (0..MAX).filter_map(|i| v.get(i).transpose()).collect()
}

fn store(v: &impl Vault, old: &[String], new: &[String]) -> Res<()> {
    for i in 0..MAX {
        // nur Geaendertes schreiben; alte Luecken werden dabei geschlossen
        if i >= new.len() || old.get(i) != new.get(i) {
            v.set(i, new.get(i).map(String::as_str))?;
        }
    }
    Ok(())
}

fn remember(v: &impl Vault, password: &str) -> Res<()> {
    if password.is_empty() || password.contains(['\n', '\r', '\0']) {
        return Err("Dieses Passwort lässt sich nicht merken.".into());
    }
    let old = load(v)?;
    let mut new = vec![password.to_string()];
    new.extend(old.iter().filter(|p| *p != password).cloned());
    new.truncate(MAX);
    store(v, &old, &new)
}

/// Holt das Passwort nach oben. Hat der Nutzer es inzwischen geloescht, bleibt es weg.
fn raise(v: &impl Vault, password: &str) -> Res<()> {
    if load(v)?.iter().any(|p| p == password) { remember(v, password) } else { Ok(()) }
}

fn forget(v: &impl Vault, password: &str) -> Res<()> {
    let old = load(v)?;
    let new: Vec<String> = old.iter().filter(|p| *p != password).cloned().collect();
    store(v, &old, &new)
}

struct Windows(String);

#[cfg(windows)]
impl Windows {
    fn entry(&self, slot: usize) -> Res<keyring::Entry> {
        keyring::Entry::new(&self.0, &format!("Archivpasswort {}", slot + 1)).map_err(|_| VAULT_ERROR.into())
    }
}

#[cfg(windows)]
impl Vault for Windows {
    fn get(&self, slot: usize) -> Res<Option<String>> {
        match self.entry(slot)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(VAULT_ERROR.into()),
        }
    }
    fn set(&self, slot: usize, value: Option<&str>) -> Res<()> {
        let e = self.entry(slot)?;
        match value.map_or_else(|| e.delete_credential(), |p| e.set_password(p)) {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(VAULT_ERROR.into()),
        }
    }
}

#[cfg(not(windows))]
impl Vault for Windows {
    fn get(&self, _slot: usize) -> Res<Option<String>> {
        Ok(None)
    }
    fn set(&self, _slot: usize, _value: Option<&str>) -> Res<()> {
        Err(VAULT_ERROR.into())
    }
}

static CHANGES: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Nie zwei Zugriffe zugleich. Blockiert.
fn in_vault<T>(f: impl FnOnce(&Windows) -> Res<T>) -> Res<T> {
    let _one = CHANGES.lock().map_err(crate::err)?;
    f(&Windows("Velo".into()))
}

/// Im Hintergrund, weil der Zugriff auf den Windows-Speicher die Oberflaeche aufhalten wuerde.
async fn with_vault<T: Send + 'static>(f: impl FnOnce(&Windows) -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(move || in_vault(f)).await.map_err(crate::err)?
}

/// Alle gemerkten Passwoerter, zuletzt benutzte zuerst. Blockiert, nur fuer den Hintergrund.
pub fn known() -> Res<Vec<String>> {
    in_vault(load)
}

/// Bringt ein gemerktes Passwort nach oben, mit `new` merkt es sich auch ein neues. Blockiert, nur
/// fuer den Hintergrund.
pub fn keep(password: &str, new: bool) -> Res<()> {
    in_vault(|v| if new { remember(v, password) } else { raise(v, password) })
}

#[tauri::command]
pub async fn archive_passwords() -> Res<Vec<String>> {
    with_vault(load).await
}

#[tauri::command]
pub async fn forget_archive_password(password: String) -> Res<()> {
    with_vault(move |v| forget(v, &password)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::BTreeMap};

    #[derive(Default)]
    struct Memory(RefCell<BTreeMap<usize, String>>);

    impl Vault for Memory {
        fn get(&self, slot: usize) -> Res<Option<String>> {
            Ok(self.0.borrow().get(&slot).cloned())
        }
        fn set(&self, slot: usize, value: Option<&str>) -> Res<()> {
            match value {
                Some(p) => self.0.borrow_mut().insert(slot, p.into()),
                None => self.0.borrow_mut().remove(&slot),
            };
            Ok(())
        }
    }

    #[test]
    fn zuletzt_benutztes_passwort_steht_oben_und_nur_einmal() {
        let v = Memory::default();
        for p in ["a", "b", "c", "a"] {
            remember(&v, p).unwrap();
        }
        assert_eq!(load(&v).unwrap(), ["a", "c", "b"]);
    }

    #[test]
    fn vergessenes_taucht_beim_benutzen_nicht_wieder_auf() {
        let v = Memory::default();
        for p in ["a", "b", "c"] {
            remember(&v, p).unwrap();
        }
        raise(&v, "a").unwrap();
        assert_eq!(load(&v).unwrap(), ["a", "c", "b"]);
        forget(&v, "a").unwrap();
        raise(&v, "a").unwrap();
        assert_eq!(load(&v).unwrap(), ["c", "b"]);
    }

    #[test]
    fn vergessen_laesst_keine_reste_zurueck() {
        let v = Memory::default();
        for p in ["a", "b", "c"] {
            remember(&v, p).unwrap();
        }
        forget(&v, "b").unwrap();
        forget(&v, "gibt es nicht").unwrap();
        assert_eq!(load(&v).unwrap(), ["c", "a"]);
        assert_eq!(v.0.borrow().len(), 2);
        forget(&v, "a").unwrap();
        forget(&v, "c").unwrap();
        assert!(v.0.borrow().is_empty());
    }

    #[test]
    fn hoechstens_zwanzig_und_nichts_unbrauchbares() {
        let v = Memory::default();
        for i in 0..25 {
            remember(&v, &format!("p{i}")).unwrap();
        }
        let l = load(&v).unwrap();
        assert_eq!((l.len(), l[0].as_str(), l[19].as_str()), (20, "p24", "p5"));
        for p in ["", "a\nb", "a\0"] {
            assert!(remember(&v, p).is_err());
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "benötigt den Windows-Anmeldeinformationsspeicher"]
    fn echter_windows_speicher_merkt_und_vergisst() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let v = Windows(format!("Velo-Test-{nonce}"));
        remember(&v, "geheim ä€ 1").unwrap();
        remember(&v, "zwei").unwrap();
        let gelesen = load(&v);
        forget(&v, "geheim ä€ 1").unwrap();
        forget(&v, "zwei").unwrap();
        assert_eq!(gelesen.unwrap(), ["zwei", "geheim ä€ 1"]);
        assert!(load(&v).unwrap().is_empty());
    }
}
