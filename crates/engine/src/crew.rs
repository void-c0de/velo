//! Die Verbindungen eines Downloads: wie viele laufen und welche davon gerade Fehler haben.

use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(crate) struct Crew(Mutex<Count>);

#[derive(Default)]
struct Count {
    active: usize,
    /// Davon ohne Erfolg seit dem letzten Fehler
    failing: usize,
    peak: usize,
}

impl Crew {
    pub fn active(&self) -> usize {
        self.0.lock().unwrap().active
    }

    pub fn peak(&self) -> usize {
        self.0.lock().unwrap().peak
    }
}

impl Count {
    /// Muss eine Verbindung gehen, wenn nur `allowed` bleiben duerfen? Eine gesunde nur, wenn
    /// genug andere gesunde bleiben, sonst stuende der Download mit einer gestoerten da.
    fn too_many(&self, allowed: usize, failing: bool) -> bool {
        self.active - if failing { 0 } else { self.failing } > allowed
    }
}

/// Zaehlt eine Verbindung, solange sie laeuft.
pub(crate) struct Hand {
    crew: Arc<Crew>,
    failing: bool,
    left: bool,
}

impl Hand {
    pub fn new(crew: &Arc<Crew>) -> Self {
        let mut c = crew.0.lock().unwrap();
        c.active += 1;
        c.peak = c.peak.max(c.active);
        Self { crew: crew.clone(), failing: false, left: false }
    }

    pub fn set_failing(&mut self, failing: bool) {
        if self.failing != failing {
            let mut c = self.crew.0.lock().unwrap();
            c.failing = if failing { c.failing + 1 } else { c.failing - 1 };
            self.failing = failing;
        }
    }

    pub fn too_many(&self, allowed: usize) -> bool {
        self.crew.0.lock().unwrap().too_many(allowed, self.failing)
    }

    /// Meldet diese Verbindung ab, wenn zu viele laufen. In einem Schritt, damit nicht mehrere
    /// zugleich gehen und zu wenige bleiben.
    pub fn leave(&mut self, allowed: usize) -> bool {
        let mut c = self.crew.0.lock().unwrap();
        if c.too_many(allowed, self.failing) {
            c.active -= 1;
            c.failing -= usize::from(self.failing);
            self.left = true;
        }
        self.left
    }
}

impl Drop for Hand {
    fn drop(&mut self) {
        if !self.left {
            let mut c = self.crew.0.lock().unwrap();
            c.active -= 1;
            c.failing -= usize::from(self.failing);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn die_gestoerte_verbindung_geht_nicht_die_gesunde() {
        let crew = Arc::new(Crew::default());
        let (mut good, mut bad) = (Hand::new(&crew), Hand::new(&crew));
        bad.set_failing(true);
        assert!(!good.leave(1), "nur die gestoerte blieb uebrig");
        assert!(bad.leave(1));
        assert!(!good.leave(1), "die letzte bleibt");
        drop(bad);
        assert_eq!((crew.active(), crew.peak()), (1, 2));
    }

    #[test]
    fn erholt_sich_eine_verbindung_geht_die_ueberzaehlige() {
        let crew = Arc::new(Crew::default());
        let (mut a, mut b) = (Hand::new(&crew), Hand::new(&crew));
        b.set_failing(true);
        b.set_failing(false);
        assert!(a.leave(1));
        assert!(!b.leave(1));
        drop((a, b));
        assert_eq!(crew.active(), 0);
    }
}
