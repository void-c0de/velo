//! Dateien, zu denen es fuer einen Moment keinen Eintrag gibt: belegte Namen vor dem Speichern,
//! Reste nach dem Entfernen. Sie sind vermerkt, damit nach einem Absturz nichts liegen bleibt.

use std::collections::HashSet;
use std::path::Path;

use velo_store::{Result, Store};

use crate::{file_len, path_key};

const PREFIX: &str = "aufraeumen:";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rest {
    /// Leerer Platzhalter unter dem richtigen Namen
    Name,
    /// Dazu die Teildatei
    Part,
}

pub(crate) fn note(st: &Store, path: &Path, rest: Rest) -> Result<()> {
    st.set_kv(&key(path), if rest == Rest::Part { "teil" } else { "name" })
}

pub(crate) fn done(st: &Store, path: &Path) -> Result<()> {
    st.delete_kv(&key(path))
}

/// Nach einem Schaden ist offen, ob die Vermerke noch stimmen: lieber Reste liegen lassen.
pub(crate) fn forget(st: &Store) -> Result<()> {
    st.kv_with_prefix(PREFIX)?.iter().try_for_each(|(key, _)| st.delete_kv(key))
}

fn key(path: &Path) -> String {
    format!("{PREFIX}{}", path.to_string_lossy())
}

/// Beim Start: raeumt auf, wozu ein Absturz keine Zeit liess. Was ein Eintrag benutzt, bleibt, und
/// unter dem richtigen Namen verschwindet nur eine leere Datei.
pub(crate) fn clean_up(st: &Store) -> Result<()> {
    let notes = st.kv_with_prefix(PREFIX)?;
    if notes.is_empty() {
        return Ok(());
    }
    let used: HashSet<String> = st.paths()?.iter().map(|(p, _)| path_key(p)).collect();
    for (key, what) in notes {
        let path = Path::new(&key[PREFIX.len()..]);
        if !used.contains(&path_key(path)) {
            if !path.ancestors().last().is_some_and(Path::is_dir) {
                continue; // Laufwerk fehlt gerade: beim naechsten Start
            }
            if what == "teil" {
                let _ = std::fs::remove_file(velo_engine::part_path(path));
            }
            if file_len(path) == Some(0) {
                let _ = std::fs::remove_file(path);
            }
        }
        st.delete_kv(&key)?;
    }
    Ok(())
}
