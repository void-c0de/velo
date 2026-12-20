//! Dateiprüfsummen: fertige Downloads gegen eine veröffentlichte Summe abgleichen.

use std::{fs::File, io::Read, path::Path};

use serde::{Deserialize, Serialize};
use sha2::Digest;
use tauri::State;

use crate::{AppState, Res, err};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Algorithm {
    Sha256,
    Sha1,
    Md5,
    Crc32,
}

impl Algorithm {
    fn hex_len(self) -> usize {
        match self {
            Self::Sha256 => 64,
            Self::Sha1 => 40,
            Self::Md5 => 32,
            Self::Crc32 => 8,
        }
    }
}

#[derive(Serialize)]
pub struct Checksum {
    value: String,
    /// `None`, wenn kein Vergleichswert angegeben wurde.
    matches: Option<bool>,
}

fn read_blocks(file: &mut File, mut update: impl FnMut(&[u8])) -> std::io::Result<()> {
    let mut buffer = vec![0; 256 * 1024];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(()),
            n => update(&buffer[..n]),
        }
    }
}

fn digest<D: Digest>(file: &mut File) -> std::io::Result<String> {
    let mut hasher = D::new();
    read_blocks(file, |block| hasher.update(block))?;
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn check(path: &Path, algorithm: Algorithm, expected: Option<&str>) -> Res<Checksum> {
    let expected = expected.map(|e| e.trim().to_ascii_lowercase()).filter(|e| !e.is_empty());
    if let Some(e) = &expected
        && (e.len() != algorithm.hex_len() || !e.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(format!("Die Prüfsumme muss aus {} Hex-Zeichen bestehen.", algorithm.hex_len()));
    }
    let mut file = File::open(path).map_err(err)?;
    let value = match algorithm {
        Algorithm::Sha256 => digest::<sha2::Sha256>(&mut file),
        Algorithm::Sha1 => digest::<sha1::Sha1>(&mut file),
        Algorithm::Md5 => digest::<md5::Md5>(&mut file),
        Algorithm::Crc32 => {
            let mut hasher = crc32fast::Hasher::new();
            read_blocks(&mut file, |block| hasher.update(block)).map(|()| format!("{:08x}", hasher.finalize()))
        }
    }
    .map_err(err)?;
    Ok(Checksum { matches: expected.map(|e| e == value), value })
}

#[tauri::command]
pub async fn check_file(s: State<'_, AppState>, id: i64, algorithm: Algorithm, expected: Option<String>) -> Res<Checksum> {
    let item = s.mgr.get(id).map_err(err)?;
    if item.state != velo_store::State::Done {
        return Err("Der Download ist noch nicht fertig.".into());
    }
    tauri::async_runtime::spawn_blocking(move || check(Path::new(&item.path), algorithm, expected.as_deref()))
        .await
        .map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn berechnet_alle_vorgesehenen_dateipruefsummen() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(b"abc").unwrap();
        for (algorithm, expected) in [
            (Algorithm::Sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
            (Algorithm::Sha1, "a9993e364706816aba3e25717850c26c9cd0d89d"),
            (Algorithm::Md5, "900150983cd24fb0d6963f7d28e17f72"),
            (Algorithm::Crc32, "352441c2"),
        ] {
            let comparison = format!(" {} ", expected.to_uppercase());
            let actual = check(file.path(), algorithm, Some(&comparison)).unwrap();
            assert_eq!(actual.value, expected);
            assert_eq!(actual.matches, Some(true));
        }
    }

    #[test]
    fn unterscheidet_fehlende_abweichende_und_ungueltige_vergleichswerte() {
        let file = tempfile::NamedTempFile::new().unwrap();
        assert_eq!(check(file.path(), Algorithm::Crc32, None).unwrap().matches, None);
        assert_eq!(check(file.path(), Algorithm::Crc32, Some("ffffffff")).unwrap().matches, Some(false));
        assert!(check(file.path(), Algorithm::Crc32, Some("🧪000000")).is_err());
        assert!(check(file.path(), Algorithm::Sha256, Some("00000000")).is_err());
    }

    #[test]
    fn verarbeitet_dateien_ueber_mehrere_lesebloecke() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(&vec![b'a'; 1_000_000]).unwrap();
        assert_eq!(
            check(file.path(), Algorithm::Sha256, None).unwrap().value,
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }
}
