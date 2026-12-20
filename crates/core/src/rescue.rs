//! Kaputte oder gesperrte Datenbank: Velo startet trotzdem. Eine kaputte Datei wird beiseitegelegt,
//! nie geloescht, und der Aufrufer erfaehrt davon, um es dem Nutzer zu sagen.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use velo_store::{State, Store, beside};

use crate::{ASKS_AUTOSTART_KEY, Error, Manager, Result, SETTINGS_KEY, Settings, tidy, unix_seconds};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Kaputt. Die alte Datei liegt jetzt unter `aside`, `kept` Eintraege liessen sich uebernehmen.
    Damaged { aside: PathBuf, kept: usize },
    /// Gesperrt oder nicht lesbar. Nichts wurde angeruehrt, diese Sitzung wird nicht gespeichert.
    Unavailable { reason: String },
}

impl Manager {
    /// Wie [`open`](Self::open), kommt aber auch ohne brauchbare Datenbank hoch. Einstellungen
    /// werden uebernommen, soweit sie noch lesbar sind, sonst gelten `defaults`.
    pub fn open_or_rescue(db: &Path, defaults: Settings) -> Result<(Self, Option<Trouble>)> {
        let error = match Self::open(db, defaults.clone()) {
            Ok(m) => return Ok((m, None)),
            Err(e) => e,
        };
        let error = if matches!(&error, Error::Store(e) if e.is_damaged()) {
            match Self::replace_damaged(db, &defaults) {
                Ok((m, trouble)) => return Ok((m, Some(trouble))),
                Err(e) => e,
            }
        } else {
            error
        };
        let store = Store::open_in_memory()?;
        store.set_kv(ASKS_AUTOSTART_KEY, "1")?;
        if let Some(s) = velo_store::peek_kv(db, SETTINGS_KEY) {
            store.set_kv(SETTINGS_KEY, &s)?;
        }
        Ok((Self::with_store(store, defaults)?, Some(Trouble::Unavailable { reason: error.to_string() })))
    }

    /// Erst ist die neue Datenbank fertig, dann weicht die alte. Geht etwas schief, liegt sie wieder
    /// an ihrem Platz, und der naechste Start versucht es erneut.
    fn replace_damaged(db: &Path, defaults: &Settings) -> Result<(Self, Trouble)> {
        let new = beside(db, ".neu");
        discard(&new);
        let built = build(db, &new).and_then(|kept| Ok((kept, set_aside(db)?)));
        let (kept, aside) = built.inspect_err(|_| discard(&new))?;
        match rename(&new, db).map_err(Error::from).and_then(|()| Self::open(db, defaults.clone())) {
            Ok(m) => Ok((m, Trouble::Damaged { aside, kept })),
            Err(e) => {
                discard(&new);
                for end in ["-wal", "-shm"] {
                    let _ = std::fs::remove_file(beside(db, end));
                    let _ = std::fs::rename(beside(&aside, end), beside(db, end));
                }
                // Der Grund nennt dann, wo die alte liegt
                let place = |back: std::io::Error| [e.to_string(), back.to_string(), aside.display().to_string()].join(", ");
                rename(&aside, db).map_err(|back| std::io::Error::other(place(back)))?;
                Err(e)
            }
        }
    }
}

/// Neue Datenbank mit allem, was in der kaputten noch lesbar ist. Liefert die Anzahl der Downloads.
fn build(damaged: &Path, new: &Path) -> Result<usize> {
    let store = Store::open(new)?;
    let kept = store.salvage(damaged)?;
    tidy::forget(&store)?;
    store.set_kv(ASKS_AUTOSTART_KEY, "1")?;
    if store.get_kv(SETTINGS_KEY)?.is_none() {
        // Vielleicht war ein VPN gewaehlt: Ohne die Einstellungen laedt nichts von selbst los
        for r in store.list()?.iter().filter(|r| matches!(r.state, State::Queued | State::Running)) {
            store.set_state(r.id, State::Paused, None)?;
        }
    }
    Ok(kept)
}

/// Nur fuer die eigene, noch nicht benutzte Datenbank.
fn discard(new: &Path) {
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(beside(new, end));
    }
}

/// `velo.db` -> `velo.db.kaputt-<Zeit>`, samt WAL unter dem passenden Namen.
fn set_aside(db: &Path) -> std::io::Result<PathBuf> {
    let now = unix_seconds();
    let aside = (now..).map(|t| beside(db, &format!(".kaputt-{t}"))).find(|p| !p.exists()).expect("endlos");
    rename(db, &aside)?;
    for end in ["-wal", "-shm"] {
        let _ = std::fs::rename(beside(db, end), beside(&aside, end));
    }
    Ok(aside)
}

/// Mit Geduld: Virenscanner halten eine Datei manchmal kurz fest.
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    while let Err(e) = std::fs::rename(from, to) {
        tries += 1;
        if tries > 20 {
            return Err(e);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Gespeicherte Einstellungen. Was davon nicht lesbar ist, faellt auf die Vorgabe zurueck, der Rest
/// bleibt. Die Bindung ans VPN geht dabei nie still verloren: im Zweifel gesperrt.
pub(crate) fn read_settings(json: &str, defaults: Settings) -> Settings {
    if let Ok(s) = serde_json::from_str(json) {
        return s;
    }
    let Ok(Value::Object(saved)) = serde_json::from_str(json) else { return defaults };
    let parse = |v: &Value| serde_json::from_value::<Settings>(v.clone()).ok();
    let mut all = serde_json::to_value(&defaults).expect("Settings sind serialisierbar");
    for (key, value) in saved {
        let value = if key == "interface" && !value.is_null() && !value.is_string() { "".into() } else { value };
        let old = std::mem::replace(&mut all[key.as_str()], value);
        if parse(&all).is_none() {
            all[key.as_str()] = old;
        }
    }
    parse(&all).unwrap_or(defaults)
}
