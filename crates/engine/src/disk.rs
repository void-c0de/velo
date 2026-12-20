//! Freier Platz auf dem Ziellaufwerk, Papierkorb.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Freie Bytes auf dem Laufwerk von `path` (muss noch nicht existieren).
#[cfg(windows)]
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let dir = path.ancestors().find(|p| p.is_dir())?;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: nullterminierter Pfad, gueltiger Ausgabezeiger
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
pub fn free_space(_: &Path) -> Option<u64> {
    None
}

/// Bytes, die eine Datei auf dem Laufwerk wirklich belegt. Luecken zaehlen nicht, 0 ohne Datei.
#[cfg(windows)]
pub fn allocated(path: &Path) -> u64 {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::GetLastError;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut high = 0;
    // SAFETY: nullterminierter Pfad, gueltiger Ausgabezeiger
    let low = unsafe { windows_sys::Win32::Storage::FileSystem::GetCompressedFileSizeW(wide.as_ptr(), &mut high) };
    // SAFETY: liest nur den Fehlerwert dieses Threads. u32::MAX ist auch eine gueltige Laenge.
    if low == u32::MAX && unsafe { GetLastError() } != 0 {
        return 0;
    }
    u64::from(high) << 32 | u64::from(low)
}

#[cfg(not(windows))]
pub fn allocated(_: &Path) -> u64 {
    0
}

/// Ab dieser Laenge (UTF-16) kann der Papierkorb nicht mit Pfaden umgehen.
const MAX_TRASH_PATH: usize = 260;

/// Legt Dateien in den Papierkorb, alle in einem Aufruf. Ergebnis je Datei in derselben
/// Reihenfolge: `Ok`, wenn sie danach wirklich weg ist (auch, wenn es sie schon vorher nicht gab).
/// Blockiert, auch durch Rueckfragen von Windows: nur in `spawn_blocking` aufrufen.
pub fn trash(paths: &[PathBuf]) -> Vec<Result<(), String>> {
    trash_with(paths, shell_trash)
}

fn trash_with(paths: &[PathBuf], shell: impl FnOnce(&[PathBuf]) -> Result<(), String>) -> Vec<Result<(), String>> {
    let checked: Vec<_> = paths.iter().map(|p| trashable(p)).collect();
    let there: Vec<PathBuf> = checked.iter().flatten().flatten().cloned().collect();
    let done = if there.is_empty() { Ok(()) } else { shell(&there) };
    checked
        .into_iter()
        .map(|p| match p? {
            Some(p) if !gone(&p) => Err(match &done {
                Ok(()) => "Die Datei ist noch da. Wird sie gerade verwendet?".into(),
                Err(e) => format!("Nicht in den Papierkorb gelegt: {e}"),
            }),
            _ => Ok(()),
        })
        .collect()
}

fn gone(p: &Path) -> bool {
    matches!(p.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound)
}

/// Voller Pfad, wie ihn der Papierkorb braucht. `None`: Die Datei gibt es nicht mehr.
fn trashable(p: &Path) -> Result<Option<PathBuf>, String> {
    let text = p.to_string_lossy();
    if !p.is_absolute() || text.contains('\0') {
        return Err("Kein vollständiger Pfad.".into());
    }
    // Platzhalter loest Windows selbst auf, das traefe andere Dateien. Trifft auch `\\?\`.
    if text.contains(['*', '?']) {
        return Err("Der Papierkorb kann mit diesem Pfad nicht umgehen.".into());
    }
    let p = std::path::absolute(p).map_err(|e| e.to_string())?;
    if utf16_len(&p) >= MAX_TRASH_PATH {
        return Err("Der Pfad ist zu lang für den Papierkorb.".into());
    }
    match p.symlink_metadata() {
        Ok(m) if m.is_dir() => Err("Das ist ein Ordner, keine Datei.".into()),
        Ok(_) => Ok(Some(p)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(windows)]
fn utf16_len(p: &Path) -> usize {
    std::os::windows::ffi::OsStrExt::encode_wide(p.as_os_str()).count()
}

#[cfg(not(windows))]
fn utf16_len(p: &Path) -> usize {
    p.to_string_lossy().encode_utf16().count()
}

#[cfg(windows)]
fn shell_trash(paths: &[PathBuf]) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW,
        SHFileOperationW,
    };
    // Jeder Pfad endet mit einer Null, die Liste mit einer weiteren
    let from: Vec<u16> = paths.iter().flat_map(|p| p.as_os_str().encode_wide().chain([0])).chain([0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING) as u16,
        ..Default::default()
    };
    // SAFETY: `from` ist doppelt nullterminiert und lebt laenger als der Aufruf
    let code = unsafe { SHFileOperationW(&mut op) };
    if op.fAnyOperationsAborted != 0 {
        Err("abgebrochen".into())
    } else if code != 0 {
        Err(format!("Windows meldet Fehler {code:#x}"))
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn shell_trash(_: &[PathBuf]) -> Result<(), String> {
    Err("Papierkorb gibt es nur unter Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(dir: &tempfile::TempDir, name: &str) -> PathBuf {
        let p = dir.path().join(name);
        std::fs::write(&p, b"x").unwrap();
        p
    }

    #[test]
    fn papierkorb_prueft_jede_datei_einzeln() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) = (file(&dir, "a.zip"), file(&dir, "b.zip"), dir.path().join("fehlt.zip"));
        let mut calls = 0;
        let r = trash_with(&[a.clone(), b.clone(), c], |given| {
            calls += 1;
            assert_eq!(given, [a.clone(), b.clone()], "alles auf einmal, Fehlendes gar nicht");
            std::fs::remove_file(&a).unwrap();
            Err("belegt".into())
        });
        assert_eq!(calls, 1);
        assert_eq!(r[0], Ok(()), "weg ist weg");
        assert!(r[1].as_ref().unwrap_err().contains("belegt"));
        assert_eq!(r[2], Ok(()), "war schon weg");
        assert!(b.exists());
    }

    #[test]
    fn papierkorb_meldet_erfolg_nur_wenn_die_datei_weg_ist() {
        let dir = tempfile::tempdir().unwrap();
        let a = file(&dir, "a.zip");
        assert!(trash_with(&[a], |_| Ok(()))[0].is_err());
    }

    /// Platzhalter wuerden fremde Dateien treffen, Ordner ihren ganzen Inhalt.
    #[test]
    fn papierkorb_nimmt_nur_volle_pfade_einzelner_dateien() {
        let dir = tempfile::tempdir().unwrap();
        file(&dir, "a.zip");
        let long = dir.path().join(format!("{}.zip", "x".repeat(260)));
        let verbatim = PathBuf::from(format!(r"\\?\{}", dir.path().join("a.zip").display()));
        let bad = [
            PathBuf::new(),
            "a.zip".into(),
            dir.path().join("*.zip"),
            dir.path().join("?.zip"),
            dir.path().join("a.zip\0b.zip"),
            dir.path().to_path_buf(),
            long,
            verbatim,
        ];
        let r = trash_with(&bad, |_| panic!("darf nie bei Windows ankommen"));
        assert_eq!(r.len(), bad.len());
        for (r, p) in r.iter().zip(&bad) {
            assert!(r.is_err(), "{p:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn papierkorb_bekommt_pfade_mit_rueckstrichen() {
        let dir = tempfile::tempdir().unwrap();
        let a = file(&dir, "a.zip");
        let slashes = PathBuf::from(a.to_string_lossy().replace('\\', "/"));
        let r = trash_with(&[slashes], |given| {
            assert_eq!(given[0].as_os_str(), a.as_os_str());
            std::fs::remove_file(&given[0]).map_err(|e| e.to_string())
        });
        assert_eq!(r, [Ok(())]);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "legt eine winzige Testdatei in den echten Papierkorb"]
    fn echter_papierkorb() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (file(&dir, "velo-papierkorb-test.txt"), file(&dir, "bleibt.txt"));
        assert_eq!(trash(std::slice::from_ref(&a)), [Ok(())]);
        assert!(!a.exists());
        assert!(b.exists());
    }
}
