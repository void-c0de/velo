//! Persistenz in SQLite (WAL-Modus): Downloads, Status, Checkpoints fuers Fortsetzen.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::types::Value;
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use velo_engine::ProbeInfo;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Datenbank: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("Dateifehler: {0}")]
    Io(#[from] std::io::Error),
    #[error("Gespeicherte Daten ungueltig: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Download {0} existiert nicht")]
    NotFound(i64),
}
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// Die Datei selbst ist kaputt oder gar keine Datenbank. Warten hilft dann nicht.
    pub fn is_damaged(&self) -> bool {
        use ErrorCode::{DatabaseCorrupt, NotADatabase};
        matches!(self, Error::Sql(e) if matches!(e.sqlite_error_code(), Some(DatabaseCorrupt | NotADatabase)))
    }
}

/// `velo.db` -> `velo.db<end>`
pub fn beside(path: &Path, end: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(end);
    p.into()
}

/// Oeffnet eine Kopie einer kaputten oder gesperrten Datenbank, das Original bleibt unberuehrt.
fn with_copy<T>(path: &Path, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    let copy = beside(path, ".lesen");
    let read = || {
        std::fs::copy(path, &copy)?;
        let _ = std::fs::copy(beside(path, "-wal"), beside(&copy, "-wal"));
        f(&Connection::open(&copy)?)
    };
    let out = read();
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(beside(&copy, end));
    }
    out
}

/// Liest einen Wert aus einer Datenbank, die sich nicht oeffnen laesst.
pub fn peek_kv(path: &Path, key: &str) -> Option<String> {
    let sql = "SELECT value FROM kv NOT INDEXED WHERE key = ?1";
    with_copy(path, |db| Ok(db.query_row(sql, [key], |r| r.get(0))?)).ok()
}

/// Reicht jede noch lesbare Zeile an `f`. Von beiden Enden bis zur kaputten Stelle, dazwischen einzeln.
fn readable_rows(db: &Connection, table: &str, cols: &str, mut f: impl FnMut(Vec<Value>) -> Result<()>) -> Result<()> {
    let mut scan = |wanted: &str, order: &str, from: i64, to: i64| -> Result<Option<i64>> {
        let sql = format!("SELECT rowid, {cols} FROM {table} NOT INDEXED WHERE {wanted} ORDER BY rowid {order}");
        let Ok(mut st) = db.prepare(&sql) else { return Ok(None) };
        let n = st.column_count();
        let mut rows = st.query([from, to])?;
        let mut last = None;
        while let Ok(Some(r)) = rows.next() {
            let Ok(id) = r.get(0) else { break };
            // Verweisen kaputte Seiten im Kreis, kaeme man sonst nie ans Ende
            if last.is_some_and(|l| if order == "ASC" { id <= l } else { id >= l }) {
                break;
            }
            last = Some(id);
            f((1..n).map(|i| r.get(i)).collect::<rusqlite::Result<_>>()?)?;
        }
        Ok(last)
    };
    const RANGE: &str = "rowid > ?1 AND rowid < ?2";
    let low = scan(RANGE, "ASC", i64::MIN, i64::MAX)?.unwrap_or(0);
    let high = scan(RANGE, "DESC", low, i64::MAX)?.unwrap_or(i64::MAX);
    for id in (low.saturating_add(1)..high).take(50_000) {
        scan("rowid = ?1 AND rowid < ?2", "ASC", id, high)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Queued,
    Running,
    Paused,
    Done,
    Failed,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            State::Queued => "queued",
            State::Running => "running",
            State::Paused => "paused",
            State::Done => "done",
            State::Failed => "failed",
        }
    }
    fn parse(s: &str) -> State {
        match s {
            "running" => State::Running,
            "paused" => State::Paused,
            "done" => State::Done,
            "failed" => State::Failed,
            _ => State::Queued,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DownloadRow {
    pub id: i64,
    pub url: String,
    pub path: PathBuf,
    pub info: ProbeInfo,
    pub state: State,
    pub done_bytes: u64,
    pub connections: u32,
    pub limit_bps: u64,
    pub category: Option<String>,
    pub error: Option<String>,
    pub created_at: i64,
    pub finished_at: Option<i64>,
    pub retry_at: Option<i64>,
    pub scheduled_at: Option<i64>,
    pub pause_at: Option<i64>,
    /// Platz in der Warteschlange, kleinster zuerst
    pub position: i64,
    /// Zusaetzliche Header (Cookie, Referer, User-Agent aus dem Browser). Fertige haben keine mehr.
    pub headers: Vec<(String, String)>,
}

pub struct NewDownload<'a> {
    pub url: &'a str,
    pub path: &'a Path,
    pub info: &'a ProbeInfo,
    pub state: State,
    pub connections: u32,
    pub limit_bps: u64,
    pub category: Option<&'a str>,
    pub headers: &'a [(String, String)],
    pub retry_at: Option<i64>,
    pub scheduled_at: Option<i64>,
}
const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS downloads (
    id           INTEGER PRIMARY KEY,
    url          TEXT    NOT NULL,
    path         TEXT    NOT NULL,
    info         TEXT    NOT NULL,          -- ProbeInfo als JSON
    state        TEXT    NOT NULL DEFAULT 'queued',
    done_bytes   INTEGER NOT NULL DEFAULT 0,
    connections  INTEGER NOT NULL DEFAULT 8,
    limit_bps    INTEGER NOT NULL DEFAULT 0,
    category     TEXT,
    error        TEXT,
    created_at   INTEGER NOT NULL DEFAULT (unixepoch()),
    finished_at  INTEGER
);
CREATE TABLE IF NOT EXISTS segments (
    download_id  INTEGER NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
    start        INTEGER NOT NULL,
    end          INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS segments_dl ON segments(download_id);
CREATE TABLE IF NOT EXISTS kv (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

/// So lange wartet ein Zugriff auf andere Programme, die die Datenbank sperren.
const WAIT: Duration = Duration::from_secs(5);

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        // Schaden weiter hinten in der Datei faellt sonst erst mitten im Betrieb auf
        let health: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        if health != "ok" {
            let code = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT);
            return Err(rusqlite::Error::SqliteFailure(code, Some(health)).into());
        }
        Self::init(db)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(db: Connection) -> Result<Self> {
        db.busy_timeout(WAIT)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.pragma_update(None, "foreign_keys", "ON")?;
        // Geloeschtes (Cookies) wirklich ueberschreiben statt nur freigeben
        db.pragma_update(None, "secure_delete", "ON")?;
        db.execute_batch(SCHEMA)?;
        // Migration: Spalte "headers" (ab 0.1 P3)
        let has_headers: bool = db
            .prepare("SELECT 1 FROM pragma_table_info('downloads') WHERE name = 'headers'")?
            .exists([])?;
        if !has_headers {
            db.execute_batch("ALTER TABLE downloads ADD COLUMN headers TEXT")?;
        }
        let has_retry_at = db
            .prepare("SELECT 1 FROM pragma_table_info('downloads') WHERE name = 'retry_at'")?
            .exists([])?;
        if !has_retry_at {
            db.execute_batch("ALTER TABLE downloads ADD COLUMN retry_at INTEGER")?;
        }
        let has_scheduled_at = db
            .prepare("SELECT 1 FROM pragma_table_info('downloads') WHERE name = 'scheduled_at'")?
            .exists([])?;
        if !has_scheduled_at {
            db.execute_batch("ALTER TABLE downloads ADD COLUMN scheduled_at INTEGER")?;
        }
        let has_pause_at = db
            .prepare("SELECT 1 FROM pragma_table_info('downloads') WHERE name = 'pause_at'")?
            .exists([])?;
        if !has_pause_at {
            db.execute_batch("ALTER TABLE downloads ADD COLUMN pause_at INTEGER")?;
        }
        let has_position = db
            .prepare("SELECT 1 FROM pragma_table_info('downloads') WHERE name = 'position'")?
            .exists([])?;
        if !has_position {
            db.execute_batch("ALTER TABLE downloads ADD COLUMN position INTEGER")?;
        }
        let has_page = db
            .prepare("SELECT 1 FROM pragma_table_info('downloads') WHERE name = 'page'")?
            .exists([])?;
        if !has_page {
            db.execute_batch("ALTER TABLE downloads ADD COLUMN page TEXT")?;
        }
        let has_click_page = db
            .prepare("SELECT 1 FROM pragma_table_info('downloads') WHERE name = 'click_page'")?
            .exists([])?;
        if !has_click_page {
            db.execute_batch("ALTER TABLE downloads ADD COLUMN click_page TEXT")?;
        }
        // Bisherige Reihenfolge behalten: aelteste zuerst, hinter allen, die schon einen Platz haben
        let last: i64 = db.query_row("SELECT COALESCE(MAX(position), 0) FROM downloads", [], |r| r.get(0))?;
        db.execute("UPDATE downloads SET position = ?1 + id WHERE position IS NULL", [last])?;
        // Bis 0.3.5 blieben die Cookies fertiger Downloads stehen
        if db.execute("UPDATE downloads SET headers = NULL WHERE state = 'done' AND headers IS NOT NULL", [])? > 0 {
            // Reste in freien Seiten und im WAL. Geht das gerade nicht, sind die Eintraege trotzdem sauber
            let _ = db.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE)");
        }
        Ok(Self { db })
    }

    /// Alles, was `f` aendert, gilt zusammen oder gar nicht. `f` darf nichts aufrufen, was selbst
    /// eine Transaktion beginnt.
    pub fn batch<T, E: From<Error>>(&self, f: impl FnOnce(&Self) -> std::result::Result<T, E>) -> std::result::Result<T, E> {
        let tx = self.db.unchecked_transaction().map_err(Error::from)?;
        let out = f(self)?;
        tx.commit().map_err(Error::from)?;
        Ok(out)
    }

    /// In `f` scheitert ein Zugriff sofort, wenn ein anderes Programm die Datenbank sperrt.
    pub fn without_waiting<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let _ = self.db.busy_timeout(Duration::ZERO);
        let out = f(self);
        let _ = self.db.busy_timeout(WAIT);
        out
    }

    /// Uebernimmt aus einer kaputten Datenbank, was noch lesbar ist. Liefert die Anzahl der Downloads.
    /// Ein Stand, der nicht zur Groesse passt, gilt nicht: Sonst fehlte der Datei am Ende ein Stueck.
    pub fn salvage(&self, damaged: &Path) -> Result<usize> {
        with_copy(damaged, |src| {
            self.batch(|st| {
                for table in ["kv", "downloads", "segments"] {
                    st.take_over(src, table)?;
                }
                let ids: Vec<i64> = st.db.prepare("SELECT id FROM downloads")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
                let mut kept = 0;
                for id in ids {
                    let Some(row) = st.get(id).ok().filter(|r| !r.url.is_empty() && r.path.is_absolute()) else {
                        st.delete(id)?;
                        continue;
                    };
                    kept += 1;
                    let rest = st.load_checkpoint(id).ok().flatten().unwrap_or_default();
                    let sum = rest.iter().map(|(a, b)| u128::from(b - a)).sum::<u128>() + u128::from(row.done_bytes);
                    let complete = sum > 0 && row.info.size.map(u128::from) == Some(sum);
                    if row.state != State::Done && !complete {
                        st.clear_checkpoint(id)?;
                    }
                }
                Ok(kept)
            })
        })
    }

    fn take_over(&self, src: &Connection, table: &str) -> Result<()> {
        let columns = |db: &Connection| -> rusqlite::Result<Vec<String>> {
            db.prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))?.query_map([], |r| r.get(0))?.collect()
        };
        // Aeltere Datenbanken kennen noch nicht jede Spalte
        let known = columns(src).unwrap_or_default();
        let cols: Vec<String> = columns(&self.db)?.into_iter().filter(|c| known.contains(c)).collect();
        if cols.is_empty() {
            return Ok(());
        }
        // "end" ist auch ein Schluesselwort
        let cols = cols.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
        let marks = vec!["?"; cols.split(", ").count()].join(", ");
        let mut insert = self.db.prepare(&format!("INSERT INTO {table} ({cols}) VALUES ({marks})"))?;
        readable_rows(src, table, &cols, |row| match insert.execute(rusqlite::params_from_iter(row)) {
            Err(e) if matches!(e.sqlite_error_code(), Some(ErrorCode::ConstraintViolation | ErrorCode::TypeMismatch)) => Ok(()),
            r => Ok(r.map(|_| ())?),
        })
    }

    pub fn journal_mode(&self) -> Result<String> {
        Ok(self.db.query_row("PRAGMA journal_mode", [], |r| r.get(0))?)
    }

    pub fn insert(&self, d: &NewDownload) -> Result<i64> {
        self.db.execute(
            "INSERT INTO downloads (url, path, info, connections, limit_bps, category, headers, retry_at, state, scheduled_at, position) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, (SELECT COALESCE(MAX(position), 0) + 1 FROM downloads))",
            params![
                d.url,
                d.path.to_string_lossy(),
                serde_json::to_string(d.info)?,
                d.connections,
                d.limit_bps as i64,
                d.category,
                (!d.headers.is_empty()).then(|| serde_json::to_string(d.headers)).transpose()?,
                d.retry_at,
                d.state.as_str(),
                d.scheduled_at,
            ],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn get(&self, id: i64) -> Result<DownloadRow> {
        self.db
            .query_row(&format!("{SELECT} WHERE id = ?1"), [id], row)
            .optional()?
            .ok_or(Error::NotFound(id))?
    }

    /// Alle Downloads, neueste zuerst.
    pub fn list(&self) -> Result<Vec<DownloadRow>> {
        let mut st = self.db.prepare(&format!("{SELECT} ORDER BY id DESC"))?;
        let rows = st.query_map([], row)?;
        let mut out = Vec::new();
        for r in rows {
            match r? {
                Ok(r) => out.push(r),
                Err(e) => {
                    // Nur dieser Eintrag fehlt, nicht die ganze Liste
                    eprintln!("Eintrag nicht lesbar: {e}");
                }
            }
        }
        Ok(out)
    }

    pub fn set_state(&self, id: i64, state: State, error: Option<&str>) -> Result<()> {
        let finished = matches!(state, State::Done).then_some(());
        let n = self.db.execute(
            "UPDATE downloads SET state = ?2, error = ?3,
                 retry_at = CASE WHEN ?2 IN ('queued', 'paused') THEN retry_at ELSE NULL END,
                 scheduled_at = CASE WHEN ?2 IN ('queued', 'paused') THEN scheduled_at ELSE NULL END,
                 pause_at = CASE WHEN ?2 IN ('queued', 'running') THEN pause_at ELSE NULL END,
                 headers = CASE WHEN ?4 THEN NULL ELSE headers END,
                 finished_at = CASE WHEN ?4 THEN unixepoch() ELSE finished_at END
             WHERE id = ?1",
            params![id, state.as_str(), error, finished.is_some()],
        )?;
        if n == 0 { Err(Error::NotFound(id)) } else { Ok(()) }
    }

    /// Neue Reihenfolge der Warteschlange: erster Eintrag zuerst.
    pub fn set_order(&self, ids: &[i64]) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        for (n, id) in ids.iter().enumerate() {
            tx.execute("UPDATE downloads SET position = ?2 WHERE id = ?1", params![id, n as i64 + 1])?;
        }
        Ok(tx.commit()?)
    }

    /// Von vorn laden, hinten anstellen.
    pub fn reset(&self, id: i64) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        self.clear_checkpoint(id)?;
        self.requeue(id)?;
        Ok(tx.commit()?)
    }

    /// Hinten anstellen, ohne Termine. Das Geladene bleibt.
    pub fn requeue(&self, id: i64) -> Result<()> {
        let n = self.db.execute(
            "UPDATE downloads SET state = 'queued', error = NULL, finished_at = NULL, retry_at = NULL,
                 scheduled_at = NULL, pause_at = NULL, position = (SELECT COALESCE(MAX(position), 0) + 1 FROM downloads)
             WHERE id = ?1",
            [id],
        )?;
        if n == 0 { Err(Error::NotFound(id)) } else { Ok(()) }
    }

    pub fn schedule(&self, id: i64, scheduled_at: Option<i64>) -> Result<()> {
        let n = self.db.execute(
            "UPDATE downloads SET scheduled_at = ?2,
                 state = CASE WHEN ?2 IS NOT NULL THEN 'queued' ELSE state END,
                 error = CASE WHEN ?2 IS NOT NULL THEN NULL ELSE error END
             WHERE id = ?1",
            params![id, scheduled_at],
        )?;
        if n == 0 { Err(Error::NotFound(id)) } else { Ok(()) }
    }

    pub fn schedule_pause(&self, id: i64, pause_at: Option<i64>) -> Result<()> {
        let n = self.db.execute("UPDATE downloads SET pause_at = ?2 WHERE id = ?1", params![id, pause_at])?;
        if n == 0 { Err(Error::NotFound(id)) } else { Ok(()) }
    }

    pub fn due_pauses(&self, now: i64) -> Result<Vec<i64>> {
        let mut query = self.db.prepare_cached(
            "SELECT id FROM downloads WHERE pause_at <= ?1 AND state IN ('queued', 'running') ORDER BY pause_at, id",
        )?;
        let ids = query.query_map([now], |row| row.get(0))?.collect::<std::result::Result<_, _>>()?;
        Ok(ids)
    }

    pub fn defer(&self, id: i64, retry_at: i64) -> Result<()> {
        self.db.execute(
            "UPDATE downloads SET retry_at = ?2 WHERE id = ?1 AND state = 'queued'",
            params![id, retry_at],
        )?;
        Ok(())
    }

    /// Hebt die Wartezeit auf.
    pub fn undefer(&self, id: i64) -> Result<()> {
        self.db.execute("UPDATE downloads SET retry_at = NULL WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn set_path_and_info(&self, id: i64, path: &Path, info: &ProbeInfo) -> Result<()> {
        self.db.execute(
            "UPDATE downloads SET path = ?2, info = ?3 WHERE id = ?1",
            params![id, path.to_string_lossy(), serde_json::to_string(info)?],
        )?;
        Ok(())
    }

    /// Aktualisiert die Probe-Info (z. B. neue Adresse nach "Adresse auffrischen").
    pub fn set_info(&self, id: i64, info: &ProbeInfo) -> Result<()> {
        self.db.execute("UPDATE downloads SET info = ?2 WHERE id = ?1", params![id, serde_json::to_string(info)?])?;
        Ok(())
    }

    /// Speichert fehlende Bereiche atomar (ersetzt den vorigen Checkpoint). Ein leerer Rest
    /// heisst "alles geladen" und wird als Bereich ohne Laenge vermerkt.
    pub fn save_checkpoint(&mut self, id: i64, remaining: &[(u64, u64)], done_bytes: u64) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM segments WHERE download_id = ?1", [id])?;
        {
            let mut st = tx.prepare_cached("INSERT INTO segments (download_id, start, end) VALUES (?1, ?2, ?3)")?;
            for &(a, b) in if remaining.is_empty() { &[(0, 0)] } else { remaining } {
                st.execute(params![id, a as i64, b as i64])?;
            }
        }
        tx.execute("UPDATE downloads SET done_bytes = ?2 WHERE id = ?1", params![id, done_bytes as i64])?;
        tx.commit()?;
        Ok(())
    }

    /// `None` = kein Checkpoint (von vorn beginnen). Leer = alles geladen.
    pub fn load_checkpoint(&self, id: i64) -> Result<Option<Vec<(u64, u64)>>> {
        let mut st = self.db.prepare_cached("SELECT start, end FROM segments WHERE download_id = ?1 ORDER BY start")?;
        let v: Vec<(u64, u64)> = st
            .query_map([id], |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)))?
            .collect::<std::result::Result<_, _>>()?;
        Ok((!v.is_empty()).then(|| v.into_iter().filter(|(a, b)| a < b).collect()))
    }

    /// Verwirft den Stand: Der naechste Start beginnt von vorn.
    pub fn clear_checkpoint(&self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM segments WHERE download_id = ?1", [id])?;
        self.db.execute("UPDATE downloads SET done_bytes = 0 WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Neue Adresse fuer dieselbe Datei (Direktlinks laufen ab).
    pub fn set_source(&self, id: i64, url: &str, headers: &[(String, String)]) -> Result<()> {
        let headers = (!headers.is_empty()).then(|| serde_json::to_string(headers)).transpose()?;
        self.db.execute("UPDATE downloads SET url = ?2, headers = ?3 WHERE id = ?1", params![id, url, headers])?;
        Ok(())
    }

    /// Webseite, die Velo selbst im Browser geoeffnet hat. Dort gibt es einen frischen Link.
    pub fn set_page(&self, id: i64, page: &str) -> Result<()> {
        self.db.execute("UPDATE downloads SET page = ?2 WHERE id = ?1", params![id, page])?;
        Ok(())
    }

    pub fn page(&self, id: i64) -> Result<Option<String>> {
        Ok(self.db.query_row("SELECT page FROM downloads WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten())
    }

    /// Webseite, auf der der Nutzer selbst geklickt hat. Dort koennen viele Downloads stehen.
    pub fn set_click_page(&self, id: i64, page: &str) -> Result<()> {
        self.db.execute("UPDATE downloads SET click_page = ?2 WHERE id = ?1", params![id, page])?;
        Ok(())
    }

    pub fn click_page(&self, id: i64) -> Result<Option<String>> {
        Ok(self.db.query_row("SELECT click_page FROM downloads WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten())
    }

    /// Zielpfade aller Eintraege, ohne den Rest zu lesen.
    pub fn paths(&self) -> Result<Vec<(PathBuf, State)>> {
        let mut st = self.db.prepare_cached("SELECT path, state FROM downloads")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?.into(), State::parse(&r.get::<_, String>(1)?))))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM downloads WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Einstellungen u. ae. als Text (JSON).
    pub fn get_kv(&self, key: &str) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self.db.query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_kv(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    pub fn kv_with_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>> {
        let mut st = self.db.prepare("SELECT key, value FROM kv WHERE substr(key, 1, length(?1)) = ?1")?;
        let rows = st.query_map([prefix], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn delete_kv(&self, key: &str) -> Result<()> {
        self.db.execute("DELETE FROM kv WHERE key = ?1", [key])?;
        Ok(())
    }

    /// Alle Eintraege, deren Schluessel mit `prefix` beginnt.
    pub fn kv_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>> {
        let mut st = self.db.prepare_cached("SELECT key, value FROM kv WHERE substr(key, 1, length(?1)) = ?1 ORDER BY key")?;
        let rows = st.query_map([prefix], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Alles in `work` zusammen oder gar nicht, und danach auch bei einem Stromausfall noch da.
    pub fn durable<T>(&self, work: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        self.db.pragma_update(None, "synchronous", "FULL")?;
        let run = || {
            let tx = self.db.unchecked_transaction()?;
            let out = work(self)?;
            tx.commit()?;
            Ok(out)
        };
        let out = run();
        let _ = self.db.pragma_update(None, "synchronous", "NORMAL");
        out
    }

    /// Nach einem Absturz: "laufende" Downloads warten wieder und laden von selbst weiter.
    pub fn recover_after_crash(&self) -> Result<usize> {
        Ok(self.db.execute("UPDATE downloads SET state = 'queued', pause_at = NULL WHERE state = 'running'", [])?)
    }
}

const SELECT: &str = "SELECT id, url, path, info, state, done_bytes, connections, limit_bps, category, error, created_at, finished_at, headers, retry_at, scheduled_at, pause_at, position FROM downloads";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Result<DownloadRow>> {
    let info: String = r.get(3)?;
    let state: String = r.get(4)?;
    let path: String = r.get(2)?;
    Ok((|| {
        Ok(DownloadRow {
            id: r.get(0)?,
            url: r.get(1)?,
            info: serde_json::from_str(&info).unwrap_or_else(|_| unknown(Path::new(&path))),
            path: PathBuf::from(path),
            state: State::parse(&state),
            done_bytes: r.get::<_, i64>(5)? as u64,
            connections: r.get(6)?,
            limit_bps: r.get::<_, i64>(7)? as u64,
            category: r.get(8)?,
            error: r.get(9)?,
            created_at: r.get(10)?,
            finished_at: r.get(11)?,
            retry_at: r.get(13)?,
            scheduled_at: r.get(14)?,
            pause_at: r.get(15)?,
            position: r.get(16)?,
            headers: match r.get::<_, Option<String>>(12)? {
                Some(h) => serde_json::from_str(&h).unwrap_or_default(),
                None => Vec::new(),
            },
        })
    })())
}

/// Angaben des Servers nicht mehr lesbar: Der Eintrag bleibt und laedt von vorn.
fn unknown(path: &Path) -> ProbeInfo {
    ProbeInfo {
        final_url: String::new(),
        size: None,
        ranges: false,
        etag: None,
        last_modified: None,
        filename: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        content_type: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dauerhaft_heisst_ganz_oder_gar_nicht() {
        let st = Store::open_in_memory().unwrap();
        st.durable(|s| s.set_kv("umzug:1", "a")).unwrap();
        let r: Result<()> = st.durable(|s| {
            s.set_kv("umzug:2", "b")?;
            Err(Error::NotFound(2))
        });
        assert!(r.is_err());
        st.set_kv("umzUg_x", "c").unwrap();
        assert_eq!(st.kv_prefix("umzug:").unwrap(), [("umzug:1".to_string(), "a".to_string())]);
    }

    #[test]
    fn schluessel_wert_speicher() {
        let st = Store::open_in_memory().unwrap();
        assert_eq!(st.get_kv("a").unwrap(), None);
        st.set_kv("a", "1").unwrap();
        st.set_kv("a", "2").unwrap();
        assert_eq!(st.get_kv("a").unwrap().as_deref(), Some("2"));
        st.delete_kv("a").unwrap();
        st.delete_kv("a").unwrap();
        assert_eq!(st.get_kv("a").unwrap(), None);
    }

    fn info() -> ProbeInfo {
        ProbeInfo {
            final_url: "https://cdn.example.org/a.iso".into(),
            size: Some(1_000_000),
            ranges: true,
            etag: Some("\"abc\"".into()),
            last_modified: None,
            filename: "a.iso".into(),
            content_type: Some("application/octet-stream".into()),
        }
    }

    fn new<'a>(info: &'a ProbeInfo, path: &'a Path) -> NewDownload<'a> {
        NewDownload {
            url: "https://example.org/a.iso",
            path,
            info,
            connections: 8,
            limit_bps: 0,
            category: Some("Programme"),
            headers: &[],
            retry_at: None,
            scheduled_at: None,
            state: State::Queued,
        }
    }

    #[test]
    fn header_werden_gespeichert() {
        let s = Store::open_in_memory().unwrap();
        let i = info();
        let p = PathBuf::from("C:/x/a.iso");
        let h = vec![("Cookie".to_string(), "sid=1; a=2".to_string()), ("Referer".to_string(), "https://example.org/".to_string())];
        let id = s.insert(&NewDownload { headers: &h, ..new(&i, &p) }).unwrap();
        assert_eq!(s.get(id).unwrap().headers, h);
        let id2 = s.insert(&new(&i, &p)).unwrap();
        assert!(s.get(id2).unwrap().headers.is_empty());
    }

    /// Cookies braucht nur, was noch laedt.
    #[test]
    fn header_fertiger_downloads_werden_geloescht() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("velo.db");
        let (i, p) = (info(), PathBuf::from("C:/x/a.iso"));
        let h = vec![("Cookie".to_string(), format!("sid=geheim{}", "x".repeat(9000)))];
        let ids: Vec<i64> = {
            let s = Store::open(&db).unwrap();
            let ids = (0..3).map(|_| s.insert(&NewDownload { headers: &h, ..new(&i, &p) }).unwrap()).collect::<Vec<_>>();
            s.set_state(ids[0], State::Done, None).unwrap();
            assert!(s.get(ids[0]).unwrap().headers.is_empty());
            for (id, state) in [(ids[1], State::Failed), (ids[1], State::Paused)] {
                s.set_state(id, state, None).unwrap();
                assert_eq!(s.get(id).unwrap().headers, h, "{state:?}");
            }
            // Stand aus 0.3.5: fertig, Cookie noch da
            s.db.execute("UPDATE downloads SET state = 'done' WHERE id = ?1", [ids[2]]).unwrap();
            s.delete(ids[1]).unwrap();
            ids
        };
        let s = Store::open(&db).unwrap();
        assert!(s.get(ids[2]).unwrap().headers.is_empty(), "Altbestand");
        drop(s);
        let raw = std::fs::read(&db).unwrap();
        assert!(!raw.windows(10).any(|w| w == b"sid=geheim"), "steht noch in der Datei");
    }

    #[test]
    fn alte_datenbank_wird_migriert() {
        // Schema vor der Spalte "headers"
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE downloads (id INTEGER PRIMARY KEY, url TEXT NOT NULL, path TEXT NOT NULL, info TEXT NOT NULL,
             state TEXT NOT NULL DEFAULT 'queued', done_bytes INTEGER NOT NULL DEFAULT 0, connections INTEGER NOT NULL DEFAULT 8,
             limit_bps INTEGER NOT NULL DEFAULT 0, category TEXT, error TEXT, created_at INTEGER NOT NULL DEFAULT (unixepoch()),
             finished_at INTEGER);",
        )
        .unwrap();
        let i = serde_json::to_string(&info()).unwrap();
        db.execute("INSERT INTO downloads (url, path, info) VALUES ('u', 'C:/a', ?1)", [i]).unwrap();
        let s = Store::init(db).unwrap();
        let rows = s.list().unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].headers.is_empty());
        // zweimal oeffnen darf nicht scheitern
        let s = Store::init(s.db).unwrap();
        assert_eq!(s.list().unwrap().len(), 1);
    }

    #[test]
    fn einfuegen_lesen_status() {
        let s = Store::open_in_memory().unwrap();
        let i = info();
        let id = s.insert(&new(&i, Path::new("C:/Downloads/a.iso"))).unwrap();
        let row = s.get(id).unwrap();
        assert_eq!(row.info, i);
        assert_eq!(row.state, State::Queued);
        assert_eq!(row.category.as_deref(), Some("Programme"));
        s.set_state(id, State::Failed, Some("timeout")).unwrap();
        let row = s.get(id).unwrap();
        assert_eq!((row.state, row.error.as_deref()), (State::Failed, Some("timeout")));
        s.set_state(id, State::Done, None).unwrap();
        assert!(s.get(id).unwrap().finished_at.is_some());
        assert!(matches!(s.get(999), Err(Error::NotFound(999))));
    }

    #[test]
    fn checkpoint_rundreise_und_ersetzen() {
        let mut s = Store::open_in_memory().unwrap();
        let i = info();
        let id = s.insert(&new(&i, Path::new("x"))).unwrap();
        assert_eq!(s.load_checkpoint(id).unwrap(), None);
        s.save_checkpoint(id, &[(500, 1000), (100, 200)], 400).unwrap();
        assert_eq!(s.load_checkpoint(id).unwrap(), Some(vec![(100, 200), (500, 1000)]));
        s.save_checkpoint(id, &[(900, 1000)], 900).unwrap();
        assert_eq!(s.load_checkpoint(id).unwrap(), Some(vec![(900, 1000)]));
        assert_eq!(s.get(id).unwrap().done_bytes, 900);
        // > 4 GB muss ueberleben
        let big = 6u64 << 30;
        s.save_checkpoint(id, &[(big, big + 10)], big).unwrap();
        assert_eq!(s.load_checkpoint(id).unwrap(), Some(vec![(big, big + 10)]));
    }

    /// "Alles geladen" ist etwas anderes als "kein Stand".
    #[test]
    fn leerer_rest_ist_nicht_kein_checkpoint() {
        let mut s = Store::open_in_memory().unwrap();
        let i = info();
        let id = s.insert(&new(&i, Path::new("x"))).unwrap();
        s.save_checkpoint(id, &[(0, 10)], 999_990).unwrap();
        s.save_checkpoint(id, &[], 1_000_000).unwrap();
        assert_eq!(s.load_checkpoint(id).unwrap(), Some(vec![]));
        assert_eq!(s.get(id).unwrap().done_bytes, 1_000_000);
        s.clear_checkpoint(id).unwrap();
        assert_eq!(s.load_checkpoint(id).unwrap(), None);
        assert_eq!(s.get(id).unwrap().done_bytes, 0, "ohne Stand ist nichts geladen");
        s.save_checkpoint(id, &[(5, 10)], 5).unwrap();
        assert_eq!(s.load_checkpoint(id).unwrap(), Some(vec![(5, 10)]));
    }

    #[test]
    fn webseite_des_browser_downloads() {
        let s = Store::open_in_memory().unwrap();
        let i = info();
        let id = s.insert(&new(&i, Path::new("C:/a"))).unwrap();
        assert_eq!(s.page(id).unwrap(), None);
        s.set_page(id, "https://h.example/1").unwrap();
        assert_eq!(s.page(id).unwrap().as_deref(), Some("https://h.example/1"));
        assert_eq!(s.page(99).unwrap(), None);
        // Die Nummer wird wieder vergeben, die Seite darf nicht mit
        s.delete(id).unwrap();
        let again = s.insert(&new(&i, Path::new("C:/a"))).unwrap();
        assert_eq!((again, s.page(again).unwrap()), (id, None));
    }

    #[test]
    fn seite_des_klicks_bleibt_getrennt_von_der_des_auftrags() {
        let s = Store::open_in_memory().unwrap();
        let i = info();
        let id = s.insert(&new(&i, Path::new("C:/a"))).unwrap();
        assert_eq!(s.click_page(id).unwrap(), None);
        s.set_click_page(id, "https://h.example/liste").unwrap();
        assert_eq!((s.page(id).unwrap(), s.click_page(id).unwrap().as_deref()), (None, Some("https://h.example/liste")));
        s.set_page(id, "https://h.example/1").unwrap();
        assert_eq!(s.click_page(id).unwrap().as_deref(), Some("https://h.example/liste"));
        assert_eq!(s.click_page(99).unwrap(), None);
        s.delete(id).unwrap();
        let again = s.insert(&new(&i, Path::new("C:/a"))).unwrap();
        assert_eq!((again, s.click_page(again).unwrap()), (id, None));
    }

    /// Bis 0.5.3 gab es nur Seiten von Auftraegen. Das bleiben sie.
    #[test]
    fn alte_datenbank_ohne_seite_des_klicks() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("velo.db");
        let i = info();
        let id = {
            let s = Store::open(&db).unwrap();
            let id = s.insert(&new(&i, Path::new("C:/a"))).unwrap();
            s.set_page(id, "https://h.example/1").unwrap();
            s.db.execute_batch("ALTER TABLE downloads DROP COLUMN click_page").unwrap();
            id
        };
        for _ in 0..2 {
            let s = Store::open(&db).unwrap();
            assert_eq!((s.page(id).unwrap().as_deref(), s.click_page(id).unwrap()), (Some("https://h.example/1"), None));
        }
        let s = Store::open(&db).unwrap();
        s.set_click_page(id, "https://h.example/liste").unwrap();
        assert_eq!(s.click_page(id).unwrap().as_deref(), Some("https://h.example/liste"));
    }

    #[test]
    fn zielpfade_aller_eintraege() {
        let s = Store::open_in_memory().unwrap();
        let i = info();
        let id = s.insert(&new(&i, Path::new("C:/a"))).unwrap();
        s.insert(&new(&i, Path::new("C:/b"))).unwrap();
        s.set_state(id, State::Done, None).unwrap();
        assert_eq!(s.paths().unwrap(), [("C:/a".into(), State::Done), ("C:/b".into(), State::Queued)]);
    }

    #[test]
    fn persistent_ueber_neustart_mit_wal() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("velo.db");
        let i = info();
        let id = {
            let mut s = Store::open(&db).unwrap();
            assert_eq!(s.journal_mode().unwrap(), "wal");
            let id = s.insert(&new(&i, Path::new("y"))).unwrap();
            s.set_state(id, State::Running, None).unwrap();
            s.save_checkpoint(id, &[(10, 20)], 10).unwrap();
            id
        }; // "Absturz": Verbindung ohne sauberes Beenden geschlossen
        let s = Store::open(&db).unwrap();
        assert_eq!(s.recover_after_crash().unwrap(), 1);
        let row = s.get(id).unwrap();
        assert_eq!(row.state, State::Queued);
        assert_eq!(s.load_checkpoint(id).unwrap(), Some(vec![(10, 20)]));
        assert_eq!(s.list().unwrap().len(), 1);
        s.delete(id).unwrap();
        assert!(s.list().unwrap().is_empty());
        assert_eq!(s.load_checkpoint(id).unwrap(), None, "kaskadierendes Loeschen");
    }
}
