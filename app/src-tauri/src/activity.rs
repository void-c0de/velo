//! Sieht regelmaessig nach, was laeuft: haelt den PC wach und meldet, wenn alles fertig ist.

use std::time::{Duration, Instant, UNIX_EPOCH};

use tauri::Manager as _;
use tauri_plugin_notification::NotificationExt;
use velo_core::Manager;

use crate::archive_queue::Queue;
use crate::awake::Awake;
use crate::notify::Notices;
use crate::{Browser, logbook, waiting::blocking};

/// Sieht der Nutzer Velo gerade vor sich?
fn in_front(app: &tauri::AppHandle) -> bool {
    let Some(w) = app.get_webview_window("main") else { return false };
    #[cfg(windows)]
    {
        // SAFETY: Abfrage ohne Voraussetzungen.
        let front = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        w.hwnd().is_ok_and(|h| h.0 == front)
    }
    #[cfg(not(windows))]
    w.is_focused().unwrap_or(false)
}

pub fn watch(app: tauri::AppHandle, mgr: Manager, browser: Browser, archives: Queue) {
    tauri::async_runtime::spawn(async move {
        let (mut awake, mut notices, mut failures) = (Awake::default(), Notices::default(), logbook::Failures::default());
        loop {
            let (m, q) = (mgr.clone(), archives.clone());
            let look = move || m.list().inspect(|items| q.observe(items, m.settings().unpack));
            if let Ok(Ok(items)) = blocking(look).await {
                failures.update(&items).into_iter().for_each(|text| logbook::error("Download", text));
                let (s, now) = (mgr.settings(), Instant::now());
                let unix = UNIX_EPOCH.elapsed().unwrap_or_default().as_secs() as i64;
                awake.update(s.keep_awake, &items, archives.active(), now, unix);
                let busy = browser.lock().unwrap().busy();
                let quiet = !s.notify || in_front(&app);
                if let Some(message) = notices.update(&items, busy, quiet, now, unix) {
                    let shown = app.notification().builder().title(message.title).body(message.body).show();
                    if let Err(e) = shown {
                        logbook::error("Benachrichtigung", e.to_string());
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}
