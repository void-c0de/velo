//! Markierung „aus dem Internet“, wie Browser sie setzen. Windows und Office warnen damit vor dem
//! Oeffnen. Laufwerke ohne Datenstroeme (FAT) kennen sie nicht, dort bleibt sie eben weg.

use std::path::Path;

/// Ohne Adresse: Links enthalten oft Zugangsschluessel.
pub const INTERNET: &[u8] = b"[ZoneTransfer]\r\nZoneId=3\r\n";

/// Mehr liest Velo beim Kopieren nicht mit, ueblich sind unter 1 KB.
#[cfg(windows)]
const MAX: u64 = 64 << 10;

#[cfg(windows)]
fn stream(file: &Path) -> std::path::PathBuf {
    let mut p = file.as_os_str().to_owned();
    p.push(":Zone.Identifier");
    p.into()
}

#[cfg(windows)]
pub fn read(file: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut mark = Vec::new();
    std::fs::File::open(stream(file)).ok()?.take(MAX).read_to_end(&mut mark).ok()?;
    Some(mark)
}

/// Aendert die Aenderungszeit der Datei.
#[cfg(windows)]
pub fn write(file: &Path, mark: &[u8]) {
    let _ = std::fs::write(stream(file), mark);
}

#[cfg(not(windows))]
pub fn read(_: &Path) -> Option<Vec<u8>> {
    None
}

#[cfg(not(windows))]
pub fn write(_: &Path, _: &[u8]) {}
