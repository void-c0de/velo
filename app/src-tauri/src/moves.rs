//! Verschieben, Umbenennen, fehlende Dateien und freier Platz fuer die Oberflaeche.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tauri::{Emitter as _, State};
use velo_core::{Manager, Moved};

use crate::archive_jobs::ArchiveJob;
use crate::waiting::blocking;
use crate::{AppState, Res, err};

#[tauri::command]
pub async fn move_items(s: State<'_, AppState>, job: State<'_, ArchiveJob>, ids: Vec<i64>, dir: PathBuf) -> Res<Vec<Moved>> {
    let (mut free, mut out) = (Vec::new(), Vec::new());
    for id in ids {
        match job.not_reading(id) {
            Ok(()) => free.push(id),
            Err(e) => out.push(Moved { id, path: s.mgr.get(id).map(|i| i.path).unwrap_or_default(), error: Some(e) }),
        }
    }
    out.extend(s.mgr.move_items(&free, &dir).await);
    Ok(out)
}

#[tauri::command]
pub fn cancel_move(s: State<'_, AppState>, ids: Vec<i64>) {
    s.mgr.cancel_move(&ids);
}

#[tauri::command]
pub async fn rename_item(s: State<'_, AppState>, job: State<'_, ArchiveJob>, id: i64, name: String) -> Res<String> {
    job.not_reading(id)?;
    s.mgr.rename_item(id, &name).await.map_err(err)
}

/// Fertige Eintraege, deren Datei nicht mehr da ist.
#[tauri::command]
pub async fn missing_files(s: State<'_, AppState>) -> Res<Vec<i64>> {
    let m = s.mgr.clone();
    blocking(move || m.missing_files().map_err(err)).await?
}

#[derive(serde::Serialize)]
pub struct Space {
    dir: String,
    drive: String,
    /// `null`: unbekannt oder nicht erreichbar
    free: Option<u64>,
}

/// Freier Platz dort, ohne Angabe im Ordner aus den Einstellungen.
#[tauri::command]
pub async fn disk_space(s: State<'_, AppState>, dir: Option<PathBuf>) -> Res<Space> {
    let m = s.mgr.clone();
    let work = move || {
        let dir = dir.unwrap_or_else(|| m.settings().download_dir);
        Space { drive: velo_core::drive(&dir), free: usable(&m, &dir), dir: dir.to_string_lossy().into_owned() }
    };
    blocking(work).await
}

/// Was Velo dort noch fuellen wuerde: Etwas bleibt immer frei.
fn usable(mgr: &Manager, dir: &Path) -> Option<u64> {
    mgr.free_space(dir).map(|free| free.saturating_sub(velo_core::RESERVE))
}

/// Meldet laufende Umzuege fuenfmal pro Sekunde und am Ende einmal die leere Liste.
pub fn watch(app: tauri::AppHandle, mgr: Manager) {
    tauri::async_runtime::spawn(async move {
        let mut last = Vec::new();
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let now = mgr.moves();
            if now != last {
                let _ = app.emit("velo://moves", &now);
                last = now;
            }
        }
    });
}
