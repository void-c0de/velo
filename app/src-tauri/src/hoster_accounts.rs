use tauri::State;
use tokio::sync::Mutex;
use velo_core::Manager;

use crate::{AppState, Res};

#[derive(Default)]
pub struct AccountChanges(Mutex<()>);

const VAULT_ERROR: &str =
    "Die Windows-Anmeldeinformationsverwaltung konnte nicht verwendet werden.";

#[cfg(windows)]
fn entry() -> Res<keyring::Entry> {
    keyring::Entry::new("Velo", "Pixeldrain").map_err(|_| VAULT_ERROR.into())
}

#[cfg(windows)]
pub fn load(manager: &Manager) -> Res<()> {
    match entry()?.get_password() {
        Ok(key) => manager
            .set_pixeldrain_key(Some(&key))
            .map_err(|_| VAULT_ERROR.into()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(VAULT_ERROR.into()),
    }
}

#[cfg(not(windows))]
pub fn load(_manager: &Manager) -> Res<()> {
    Ok(())
}

#[tauri::command]
pub fn has_pixeldrain_account(state: State<'_, AppState>) -> bool {
    state.mgr.has_pixeldrain_key()
}

#[tauri::command]
pub async fn save_pixeldrain_account(
    state: State<'_, AppState>,
    changes: State<'_, AccountChanges>,
    api_key: String,
) -> Res<()> {
    let _change = changes.0.lock().await;
    let key = api_key.trim();
    state
        .mgr
        .verify_pixeldrain_key(key)
        .await
        .map_err(crate::err)?;
    #[cfg(windows)]
    {
        entry()?
            .set_password(key)
            .map_err(|_| VAULT_ERROR.to_string())?;
        state.mgr.set_pixeldrain_key(Some(key)).map_err(crate::err)
    }
    #[cfg(not(windows))]
    Err(VAULT_ERROR.into())
}

#[tauri::command]
pub async fn remove_pixeldrain_account(
    state: State<'_, AppState>,
    changes: State<'_, AccountChanges>,
) -> Res<()> {
    let _change = changes.0.lock().await;
    #[cfg(windows)]
    {
        match entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {}
            Err(_) => return Err(VAULT_ERROR.into()),
        }
    }
    state.mgr.set_pixeldrain_key(None).map_err(crate::err)
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "benötigt den Windows-Anmeldeinformationsspeicher"]
fn speichert_und_entfernt_einen_isolierten_testschluessel() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let service = format!("Velo-Test-{nonce}");
    let test = keyring::Entry::new(&service, "Pixeldrain").unwrap();
    test.set_password("velo-test-key").unwrap();
    let gelesen = keyring::Entry::new(&service, "Pixeldrain")
        .unwrap()
        .get_password();
    test.delete_credential().unwrap();
    assert_eq!(gelesen.unwrap(), "velo-test-key");
    assert!(matches!(test.get_password(), Err(keyring::Error::NoEntry)));
}
