//! Maus und Fokus. Tests und Demo speisen hier ihren eigenen Zeiger ein, der echte bleibt unberührt.
use crate::{geometry::*, layer::Click};
use windows::Win32::{
    Foundation::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, Debug)]
pub struct Pointer {
    pub at: V,
    pub down: bool,
    /// Esc: zurück an den Anfang
    pub cancel: bool,
}

pub trait Hand: Send {
    fn pointer(&mut self) -> Pointer;
    /// Windows zieht das Fenster ab jetzt selbst weiter, die Maustaste ist noch gedrückt.
    fn native_drag(&mut self);
    /// Klick an das echte Fenster `window` weiterreichen
    fn click(&mut self, window: HWND, c: Click);
    /// Fenster nach dem Wiederherstellen aktivieren?
    fn activate(&self) -> bool {
        true
    }
    /// Messwerte nach jedem Effekt
    fn report(&mut self, _: &Report) {}
}

/// Zeitpunkte in Sekunden (`system::now`), 0 = nicht erreicht
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub kind: &'static str,
    pub start: f64,
    pub photographed: f64,
    /// Fenster getarnt, ab hier ist nur noch die Ebene zu sehen
    pub cloaked: f64,
    pub released: f64,
    pub revealed: f64,
    pub done: f64,
    /// Beim Minimieren: Knopf in der Taskleiste
    pub target: Rect,
    /// Abstände zwischen den Bildern in ms
    pub frames: Vec<f64>,
}

/// Der echte Mauszeiger
pub(crate) struct Mouse<F>(pub F);

fn pressed(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}
/// Welche echte Taste gemeint ist: `GetAsyncKeyState` und `SendInput` kennen vertauschte Maustasten nicht.
fn swapped() -> bool {
    unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 }
}
fn cursor() -> Option<POINT> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok().map(|_| p)
}

impl<F: Fn() + Send> Hand for Mouse<F> {
    fn pointer(&mut self) -> Pointer {
        // Gesperrter Bildschirm oder Nachfrage von Windows: kein Zeiger, also losgelassen
        let Some(p) = cursor() else { return Pointer { at: V::default(), down: false, cancel: true } };
        Pointer { at: v(p.x as f64, p.y as f64), down: pressed(if swapped() { VK_RBUTTON } else { VK_LBUTTON }), cancel: pressed(VK_ESCAPE) }
    }

    fn native_drag(&mut self) {
        (self.0)();
    }

    /// Nur wenn der Zeiger noch dort ist und wirklich dieses Fenster darunter liegt. Der Zeiger bewegt sich dabei nicht.
    fn click(&mut self, window: HWND, c: Click) {
        let Some(p) = cursor() else { return };
        if (v(p.x as f64, p.y as f64) - c.at).length() > 6.0 || unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) } != window {
            return;
        }
        let right = c.right != swapped();
        let (key, down, up) = if right { (VK_RBUTTON, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (VK_LBUTTON, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
        let event = |f| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: f, ..Default::default() } } };
        // Hält der Nutzer die Taste noch, kommt das Loslassen von ihm selbst
        let both = [event(down), event(up)];
        let send: &[INPUT] = if pressed(key) { both.get(..1).unwrap_or_default() } else { &both };
        unsafe { SendInput(send, size_of::<INPUT>() as i32) };
    }
}
