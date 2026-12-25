//! Fenster-Effekte: Wackeln beim Ziehen, Flaschengeist beim Minimieren, Verbrennen beim Schliessen.
//! Jeder ist einzeln schaltbar, ab Werk sind alle aus. Ist einer aus oder geht er auf diesem PC nicht,
//! passiert genau das Gewohnte. Erst der erste gebrauchte Effekt startet den Effekt-Thread.

use serde::Serialize;
use velo_core::Look;

use crate::waiting::blocking;
use crate::{Res, err};

#[cfg(windows)]
mod stage;

/// Siehe `window_effects` in der Oberflaeche
#[derive(Debug, PartialEq, Serialize)]
pub struct Available {
    available: bool,
    /// Deutscher Satz, Schluessel fuer die Uebersetzung
    reason: Option<String>,
}

/// Einmal beim Start, bevor das Fenster zu sehen ist (Haupt-Thread)
pub fn start(app: &tauri::AppHandle, look: &Look) {
    #[cfg(windows)]
    stage::start(app, look);
    #[cfg(not(windows))]
    let _ = (app, look);
}

/// Nach dem Speichern der Einstellungen. Ausgeschaltetes endet sofort und gibt alles frei.
pub fn settings_changed(look: &Look) {
    #[cfg(windows)]
    stage::switch(look);
    #[cfg(not(windows))]
    let _ = look;
}

/// Ecken und Schatten, die das echte Fenster gerade hat
pub fn shape(radius: f64, shadow: bool) {
    #[cfg(windows)]
    stage::shape(radius, shadow);
    #[cfg(not(windows))]
    let _ = (radius, shadow);
}

/// Zeigt das Fenster. `false`: Es gab noch keinen Effekt, der gewohnte Weg reicht.
pub fn show() -> bool {
    #[cfg(windows)]
    return stage::show();
    #[cfg(not(windows))]
    false
}

/// Legt das Fenster in den Tray, auf Wunsch brennend. Gilt fuer jedes Schliessen, auch Alt+F4.
pub fn close(w: &tauri::Window) {
    #[cfg(windows)]
    if stage::close() {
        return;
    }
    let _ = w.hide();
}

/// Beim Druecken der linken Maustaste in der Titelleiste, statt `startDragging`
#[tauri::command]
pub fn window_drag(window: tauri::WebviewWindow) -> Res<()> {
    #[cfg(windows)]
    if stage::drag() {
        return Ok(());
    }
    window.start_dragging().map_err(err)
}

#[tauri::command]
pub fn window_minimize(window: tauri::WebviewWindow) -> Res<()> {
    #[cfg(windows)]
    if stage::minimize() {
        return Ok(());
    }
    window.minimize().map_err(err)
}

/// Loest dasselbe Ereignis aus wie Alt+F4 und landet bei `close`.
#[tauri::command]
pub fn window_close(window: tauri::WebviewWindow) -> Res<()> {
    window.close().map_err(err)
}

/// Gehen Fenster-Effekte auf diesem PC?
#[tauri::command]
pub async fn window_effects() -> Res<Available> {
    #[cfg(windows)]
    return blocking(stage::available).await;
    #[cfg(not(windows))]
    blocking(|| Available { available: false, reason: Some("Fenster-Effekte brauchen Windows 11.".into()) }).await
}
