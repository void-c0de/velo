//! Sucht Knopf und Tray-Symbol eines Fensters in der Taskleiste, damit der Flaschengeist genau dort hineinfließt.
//! Das dauert rund 0,15 s, deshalb läuft es vorab in einem eigenen Thread.
use crate::{geometry::Rect, system};
use std::sync::{Arc, Mutex};
use windows::Win32::{
    Foundation::*,
    System::Com::*,
    UI::{Accessibility::*, HiDpi::*, WindowsAndMessaging::*},
};
use windows::core::{Result, w};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Spots {
    /// Knopf des offenen Fensters
    pub button: Option<Rect>,
    /// Symbol im Infobereich
    pub tray: Option<Rect>,
}

/// Zuletzt gefundene Lage
#[derive(Clone, Default)]
pub(crate) struct Button(Arc<Mutex<Spots>>);

impl Button {
    pub fn get(&self) -> Spots {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Im Hintergrund neu suchen
    pub fn look(&self, h: HWND) {
        let mut text = [0u16; 128];
        let n = unsafe { InternalGetWindowText(h, &mut text) }.max(0) as usize;
        let title = String::from_utf16_lossy(text.get(..n).unwrap_or_default());
        if title.is_empty() {
            return;
        }
        let slot = self.0.clone();
        // Klappt der Thread nicht, bleibt die Mitte der Taskleiste
        let _ = std::thread::Builder::new().name("effekt-taskleiste".into()).spawn(move || {
            let found = unsafe {
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                let com = CoInitializeEx(None, COINIT_MULTITHREADED);
                let r = find(&title);
                if com.is_ok() {
                    CoUninitialize();
                }
                r
            };
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = found.unwrap_or_default();
        });
    }
}

/// Namen beginnen mit dem Fenstertitel („Velo – 1 ausgeführtes Fenster“), nur Knöpfe von Programmen haben eine „Appid:“.
fn find(title: &str) -> Result<Spots> {
    unsafe {
        let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let bar = automation.ElementFromHandle(FindWindowW(w!("Shell_TrayWnd"), None)?)?;
        let buttons = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &UIA_ButtonControlTypeId.0.into())?;
        let list = bar.FindAll(TreeScope_Descendants, &buttons)?;
        let mut spots = Spots::default();
        for i in 0..list.Length()? {
            let e = list.GetElement(i)?;
            if belongs(&e.CurrentName()?.to_string(), title) {
                let r = system::rect(e.CurrentBoundingRectangle()?);
                let spot = if e.CurrentAutomationId()?.to_string().starts_with("Appid:") { &mut spots.button } else { &mut spots.tray };
                if r.w > 0.0 && r.h > 0.0 && spot.is_none() {
                    *spot = Some(r);
                }
            }
        }
        Ok(spots)
    }
}

/// „Velo“ und „Velo – 1 ausgeführtes Fenster“, aber nicht „Velociraptor“
fn belongs(name: &str, title: &str) -> bool {
    name.strip_prefix(title).is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nur_der_eigene_knopf_zaehlt() {
        assert!(belongs("Velo", "Velo") && belongs("Velo – 1 ausgeführtes Fenster", "Velo"));
        assert!(!belongs("Velociraptor", "Velo") && !belongs("Mein Velo", "Velo"));
    }

    /// Braucht ein laufendes Velo mit Knopf in der Taskleiste
    #[test]
    #[ignore = "braucht ein laufendes Velo"]
    fn findet_den_knopf_von_velo() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let t = std::time::Instant::now();
        let r = find("Velo").unwrap();
        println!("{r:?} in {:?}", t.elapsed());
        assert!(r != Spots::default());
    }
}
