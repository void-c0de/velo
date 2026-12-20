//! Stellen, an denen Tests einen Fehler der Platte oder einen Absturz einsetzen koennen.
//! Im Betrieb ist nie etwas eingesetzt.

use std::io::Result;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Gleich werden so viele Bytes in die Teildatei geschrieben
    Write(usize),
    /// Alles geladen, gleich folgt das Sichern auf die Platte
    Sync,
    /// Gleich bekommt die Datei ihren Namen
    Publish,
    /// Die Datei hat gerade ihren Namen bekommen, vermerkt ist es noch nicht
    Published,
    /// Name fuer einen neuen Download belegt, der Eintrag fehlt noch
    Reserved,
    /// Eintrag geloescht, seine Dateien noch nicht
    Removed,
}

pub type Fault = Arc<dyn Fn(Step) -> Result<()> + Send + Sync>;

#[derive(Default)]
pub struct Faults(Mutex<Option<Fault>>);

impl Faults {
    pub fn set(&self, f: Fault) {
        *self.0.lock().unwrap() = Some(f);
    }

    pub fn get(&self) -> Option<Fault> {
        self.0.lock().unwrap().clone()
    }

    pub fn check(&self, step: Step) -> Result<()> {
        self.get().map_or(Ok(()), |f| f(step))
    }
}
