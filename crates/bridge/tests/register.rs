#![cfg(windows)]
use velo_bridge::register::{self, Target};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

#[test]
fn host_wird_registriert_und_entfernt() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("velo-host.exe");
    std::fs::write(&exe, b"").unwrap();
    // eigener Test-Schluessel statt echter Browser-Schluessel
    let base = format!(r"Software\VeloTest{}", std::process::id());
    let targets = [
        Target { key: format!(r"{base}\Chrome\NativeMessagingHosts"), firefox: false },
        Target { key: format!(r"{base}\Mozilla\NativeMessagingHosts"), firefox: true },
    ];
    register::install(&exe, dir.path(), &targets).unwrap();

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let chrome: String = hkcu.open_subkey(format!(r"{base}\Chrome\NativeMessagingHosts\com.velo.app")).unwrap().get_value("").unwrap();
    let ff: String = hkcu.open_subkey(format!(r"{base}\Mozilla\NativeMessagingHosts\com.velo.app")).unwrap().get_value("").unwrap();
    let cj: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&chrome).unwrap()).unwrap();
    let fj: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&ff).unwrap()).unwrap();
    assert_eq!(cj["path"], exe.to_str().unwrap());
    assert_eq!(cj["allowed_origins"][0], format!("chrome-extension://{}/", register::CHROME_ID));
    assert!(cj.get("allowed_extensions").is_none());
    assert_eq!(fj["allowed_extensions"][0], register::FIREFOX_ID);
    assert_eq!(cj["name"], "com.velo.app");

    // zweimal ist ok (bei jedem Start)
    register::install(&exe, dir.path(), &targets).unwrap();

    register::uninstall(&targets).unwrap();
    assert!(hkcu.open_subkey(format!(r"{base}\Chrome\NativeMessagingHosts\com.velo.app")).is_err());
    assert!(hkcu.open_subkey(format!(r"{base}\Mozilla\NativeMessagingHosts\com.velo.app")).is_err());
    let _ = hkcu.delete_subkey_all(&base);
}

#[test]
fn ids_passen_zur_erweiterung() {
    // Die ID im Code muss zur Schluessel-ID der Erweiterung passen
    let id = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/extension-id.txt")).unwrap();
    assert_eq!(id.trim(), register::CHROME_ID);
    let m: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../extension/manifest.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(m["browser_specific_settings"]["gecko"]["id"], register::FIREFOX_ID);
}

#[test]
fn autostart_an_und_aus() {
    let key = format!(r"Software\VeloTestRun{}", std::process::id());
    let exe = std::path::Path::new(r"C:\Program Files\Velo\velo.exe");
    assert!(!register::autostart_enabled_at(&key).unwrap());
    register::set_autostart_at(&key, true, exe).unwrap();
    assert!(register::autostart_enabled_at(&key).unwrap());
    let v: String = RegKey::predef(HKEY_CURRENT_USER).open_subkey(&key).unwrap().get_value("Velo").unwrap();
    assert_eq!(v, r#""C:\Program Files\Velo\velo.exe" --minimized"#);
    register::set_autostart_at(&key, false, exe).unwrap();
    assert!(!register::autostart_enabled_at(&key).unwrap());
    register::set_autostart_at(&key, false, exe).unwrap(); // aus, wenn schon aus: ok
    let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&key);
}
