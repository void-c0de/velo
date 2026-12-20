//! Technische Ursachen fuer das Protokoll der App. In der Liste steht nur die kurze Meldung.

use std::sync::OnceLock;

type Sink = Box<dyn Fn(String) + Send + Sync>;

static SINK: OnceLock<Sink> = OnceLock::new();

/// Empfaenger fuer alle Meldungen, einmal pro Programm. Er darf nie warten: Aufrufer halten Sperren.
pub fn listen(f: impl Fn(String) + Send + Sync + 'static) {
    let _ = SINK.set(Box::new(f));
}

pub(crate) fn tell(text: impl FnOnce() -> String) {
    if let Some(f) = SINK.get() {
        f(text());
    }
}
