//! Haelt den PC wach, solange geladen oder entpackt wird. Der Bildschirm darf ausgehen.

use std::time::{Duration, Instant};

use velo_core::{Item, State};

/// So lange ueberbrueckt Velo Luecken, etwa nach einem Netzfehler. Sonst schliefe ein PC, an dem
/// niemand sitzt, sofort ein.
const BRIDGE: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub struct Awake {
    /// Seit wann nur noch gewartet wird
    waiting_since: Option<Instant>,
    request: Option<Request>,
}

impl Awake {
    /// `unix`: Uhrzeit in Sekunden fuer die Termine, `archive`: 7-Zip arbeitet.
    pub fn update(&mut self, enabled: bool, items: &[Item], archive: bool, now: Instant, unix: i64) {
        let on = self.wanted(items, archive, now, unix) && enabled;
        if on != self.request.is_some() {
            self.request = on.then(Request::new).flatten();
        }
    }

    fn wanted(&mut self, items: &[Item], archive: bool, now: Instant, unix: i64) -> bool {
        let running = archive || items.iter().any(|i| i.state == State::Running);
        let soon = unix + BRIDGE.as_secs() as i64;
        let starts = |i: &Item| i.state == State::Queued && i.retry_at.max(i.scheduled_at).is_none_or(|at| at <= soon);
        if running || !items.iter().any(starts) {
            self.waiting_since = None;
            return running;
        }
        now.duration_since(*self.waiting_since.get_or_insert(now)) < BRIDGE
    }
}

/// Anforderung an Windows, gilt bis zum Wegfallen.
#[cfg(windows)]
struct Request(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
impl Request {
    fn new() -> Option<Self> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Power::{PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest};
        use windows_sys::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};

        let text = crate::local("Velo lädt oder entpackt gerade", "Velo is downloading or extracting");
        let mut text: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let reason = REASON_CONTEXT {
            Version: 0,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 { SimpleReasonString: text.as_mut_ptr() },
        };
        // SAFETY: `reason` und `text` leben bis nach dem Aufruf, Windows kopiert den Text.
        let handle = unsafe { PowerCreateRequest(&reason) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return None;
        }
        // SAFETY: gueltiger Handle, der nur hier gehalten wird.
        let request = Self(unsafe { OwnedHandle::from_raw_handle(handle) });
        // SAFETY: wie oben
        (unsafe { PowerSetRequest(handle, PowerRequestSystemRequired) } != 0).then_some(request)
    }
}

#[cfg(windows)]
impl Drop for Request {
    fn drop(&mut self) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Power::{PowerClearRequest, PowerRequestSystemRequired};
        // SAFETY: Der Handle ist noch offen, erst danach schliesst ihn `OwnedHandle`.
        unsafe { PowerClearRequest(self.0.as_raw_handle(), PowerRequestSystemRequired) };
    }
}

#[cfg(not(windows))]
struct Request;

#[cfg(not(windows))]
impl Request {
    fn new() -> Option<Self> {
        Some(Self)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn item(id: i64, state: State) -> Item {
        Item {
            id,
            url: String::new(),
            filename: format!("{id}.bin"),
            path: String::new(),
            size: None,
            done: 0,
            state,
            error: None,
            resumable: true,
            category: None,
            created_at: 0,
            retry_at: None,
            scheduled_at: None,
            pause_at: None,
            position: 0,
            finished_at: None,
        }
    }

    const NOW: i64 = 1_000_000;

    #[test]
    fn wach_nur_solange_etwas_laeuft() {
        let (mut a, t) = (Awake::default(), Instant::now());
        assert!(!a.wanted(&[], false, t, NOW));
        assert!(a.wanted(&[], true, t, NOW), "Archiv");
        for (state, on) in [(State::Running, true), (State::Paused, false), (State::Done, false), (State::Failed, false)] {
            assert_eq!(a.wanted(&[item(1, state)], false, t, NOW), on, "{state:?}");
        }
    }

    #[test]
    fn kurze_luecken_lassen_den_pc_nicht_einschlafen() {
        let (mut a, t) = (Awake::default(), Instant::now());
        let queued = [item(1, State::Queued)];
        assert!(a.wanted(&queued, false, t, NOW));
        assert!(a.wanted(&queued, false, t + BRIDGE / 2, NOW), "versucht es nach einem Netzfehler noch");
        assert!(!a.wanted(&queued, false, t + BRIDGE, NOW), "nicht ewig, etwa ohne VPN");
        assert!(a.wanted(&[item(1, State::Running)], false, t + BRIDGE, NOW));
        assert!(a.wanted(&queued, false, t + BRIDGE * 2, NOW), "neue Luecke, neue Frist");

        let mut a = Awake::default();
        let later = |retry: i64, start: i64| Item { retry_at: Some(NOW + retry), scheduled_at: Some(NOW + start), ..item(1, State::Queued) };
        assert!(a.wanted(&[later(60, 0)], false, t, NOW), "gleich geht es weiter");
        assert!(!a.wanted(&[later(60, 7200)], false, t, NOW), "erst in zwei Stunden");
    }

    #[cfg(windows)]
    #[test]
    fn windows_nimmt_die_anforderung_an_und_gibt_sie_frei() {
        use windows_sys::Win32::System::Power::{CallNtPowerInformation, ES_SYSTEM_REQUIRED, SystemExecutionState};
        let needed = || {
            let mut state = 0u32;
            // SAFETY: Der Puffer ist so gross wie angegeben.
            let r = unsafe { CallNtPowerInformation(SystemExecutionState, std::ptr::null(), 0, (&raw mut state).cast(), 4) };
            assert_eq!(r, 0);
            state & ES_SYSTEM_REQUIRED != 0
        };
        let (mut a, t) = (Awake::default(), Instant::now());
        a.update(false, &[item(1, State::Running)], false, t, NOW);
        assert!(a.request.is_none(), "abgeschaltet");
        let before = needed();
        a.update(true, &[item(1, State::Running)], false, t, NOW);
        assert!(a.request.is_some() && needed());
        a.update(true, &[], false, t, NOW);
        assert!(a.request.is_none());
        // Haelt ein anderes Programm den PC wach, sagt der Gesamtstand nichts
        assert!(before || !needed());
    }
}
