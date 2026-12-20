//! Windows-Benachrichtigungen, wenn alles fertig ist oder etwas endgueltig fehlschlaegt.
//! Viele Ereignisse ergeben eine Meldung.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use velo_core::{Item, State};

use crate::local;

/// So lange sammelt Velo, bevor es etwas meldet
const COLLECT: Duration = Duration::from_secs(5);
/// Abstand zwischen zwei Meldungen
const GAP: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq)]
pub struct Message {
    pub title: String,
    pub body: String,
}

#[derive(Default)]
pub struct Notices {
    /// Stand beim letzten Mal. `None`: gerade erst gestartet, Altes wird nicht gemeldet.
    known: Option<HashMap<i64, (State, Option<i64>)>>,
    done: Vec<String>,
    failed: Vec<String>,
    /// So viele aus `failed` sind schon gemeldet
    told: usize,
    /// Letztes Ereignis, zu dem noch nichts gemeldet ist
    changed: Option<Instant>,
    sent: Option<Instant>,
}

impl Notices {
    /// `quiet`: abgeschaltet oder der Nutzer sieht gerade hin. `busy`: es kommt noch etwas ueber den
    /// Browser. `unix`: Uhrzeit in Sekunden fuer die Termine.
    pub fn update(&mut self, items: &[Item], busy: bool, quiet: bool, now: Instant, unix: i64) -> Option<Message> {
        let state = items.iter().map(|i| (i.id, (i.state, i.finished_at))).collect();
        if let Some(old) = self.known.replace(state) {
            for i in items.iter().filter(|i| old.get(&i.id) != Some(&(i.state, i.finished_at))) {
                match i.state {
                    State::Done => self.done.push(i.filename.clone()),
                    State::Failed => self.failed.push(i.filename.clone()),
                    _ => continue,
                }
                self.changed = Some(now);
            }
        }
        if quiet {
            self.clear();
            return None;
        }
        let since = |t: Option<Instant>, d| t.is_none_or(|t| now.duration_since(t) >= d);
        if self.changed.is_none() || !since(self.changed, COLLECT) || !since(self.sent, GAP) {
            return None;
        }
        // Was erst spaeter starten soll, haelt die Meldung nicht auf
        let open = |i: &Item| i.state == State::Running || (i.state == State::Queued && i.scheduled_at.is_none_or(|at| at <= unix));
        let finished = !busy && !items.iter().any(open);
        let message = if finished {
            all_done(&self.done, &self.failed)
        } else if self.failed.len() > self.told {
            failures(&self.failed[self.told..])
        } else {
            return None;
        };
        if finished {
            self.clear();
        }
        self.told = self.failed.len();
        self.changed = None;
        self.sent = Some(now);
        Some(message)
    }

    fn clear(&mut self) {
        self.done.clear();
        self.failed.clear();
        self.told = 0;
        self.changed = None;
    }
}

fn all_done(done: &[String], failed: &[String]) -> Message {
    let Some(last) = done.last() else { return failures(failed) };
    let n = done.len();
    let (title, mut body) = if n == 1 {
        (local("Download fertig", "Download finished"), last.clone())
    } else {
        (local("Downloads fertig", "Downloads finished"), format!("{n} Downloads, {} {last}", local("zuletzt", "most recently")))
    };
    if !failed.is_empty() {
        body += &format!(" · {} {}", failed.len(), local("fehlgeschlagen", "failed"));
    }
    Message { title: title.into(), body }
}

fn failures(failed: &[String]) -> Message {
    let last = failed.last().cloned().unwrap_or_default();
    if failed.len() == 1 {
        return Message { title: local("Download fehlgeschlagen", "Download failed").into(), body: last };
    }
    let title = format!("{} {}", failed.len(), local("Downloads fehlgeschlagen", "downloads failed"));
    Message { title, body: format!("{} {last}", local("Zuletzt", "Most recently")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::awake::tests::item;

    const NOW: i64 = 1_000_000;
    const SEC: Duration = Duration::from_secs(1);

    fn say(m: Option<Message>) -> Option<(String, String)> {
        m.map(|m| (m.title, m.body))
    }

    fn text(title: &str, body: &str) -> Option<(String, String)> {
        Some((title.into(), body.into()))
    }

    #[test]
    fn meldet_erst_wenn_alles_fertig_ist() {
        let (mut n, t) = (Notices::default(), Instant::now());
        let mut items = vec![item(1, State::Done), item(2, State::Running), item(3, State::Queued), item(4, State::Queued)];
        items[3].scheduled_at = Some(NOW + 3600);
        let mut at = |items: &[Item], busy, secs: u32| say(n.update(items, busy, false, t + SEC * secs, NOW));
        assert_eq!(at(&items, false, 0), None, "war schon fertig");
        items[1].state = State::Done;
        assert_eq!(at(&items, false, 2), None);
        assert_eq!(at(&items, false, 20), None, "3 fehlt noch");
        items[2].state = State::Done;
        assert_eq!(at(&items, false, 22), None, "kurz sammeln");
        assert_eq!(at(&items, true, 30), None, "kommt noch etwas ueber den Browser");
        assert_eq!(at(&items, false, 32), text("Downloads fertig", "2 Downloads, zuletzt 3.bin"));
        assert_eq!(at(&items, false, 200), None, "nur einmal");
        // Noch einmal geladen
        items[2].finished_at = Some(NOW);
        assert_eq!(at(&items, false, 202), None);
        assert_eq!(at(&items, false, 210), text("Download fertig", "3.bin"));
    }

    #[test]
    fn fasst_fehler_zusammen() {
        let (mut n, t) = (Notices::default(), Instant::now());
        let mut items: Vec<Item> = (1..=6).map(|i| item(i, State::Running)).collect();
        let mut at = |items: &[Item], secs: u32| say(n.update(items, false, false, t + SEC * secs, NOW));
        assert_eq!(at(&items, 0), None);
        items[0].state = State::Failed;
        assert_eq!(at(&items, 2), None);
        assert_eq!(at(&items, 8), text("Download fehlgeschlagen", "1.bin"));
        for (i, secs) in [(1, 10), (2, 20), (3, 30)] {
            items[i].state = State::Failed;
            assert_eq!(at(&items, secs), None, "nicht jede Sekunde eine neue");
        }
        assert_eq!(at(&items, 70), text("3 Downloads fehlgeschlagen", "Zuletzt 4.bin"));
        items[4].state = State::Done;
        items[5].state = State::Done;
        assert_eq!(at(&items, 80), None);
        assert_eq!(at(&items, 140), text("Downloads fertig", "2 Downloads, zuletzt 6.bin · 4 fehlgeschlagen"));
        assert_eq!(at(&items, 300), None);
    }

    #[test]
    fn wartende_wiederholung_ist_kein_fehlschlag() {
        let (mut n, t) = (Notices::default(), Instant::now());
        n.update(&[item(1, State::Running)], false, false, t, NOW);
        let retry = Item { error: Some("Keine Verbindung".into()), retry_at: Some(NOW + 60), ..item(1, State::Queued) };
        for secs in [2, 10, 100] {
            assert_eq!(n.update(std::slice::from_ref(&retry), false, false, t + SEC * secs, NOW), None);
        }
    }

    #[test]
    fn schweigt_solange_der_nutzer_hinsieht() {
        let (mut n, t) = (Notices::default(), Instant::now());
        n.update(&[item(1, State::Running)], false, true, t, NOW);
        assert_eq!(n.update(&[item(1, State::Done)], false, true, t + SEC, NOW), None);
        assert_eq!(n.update(&[item(1, State::Done)], false, false, t + SEC * 60, NOW), None, "hat er schon gesehen");
    }
}
