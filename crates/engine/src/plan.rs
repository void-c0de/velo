//! Segment-Planung mit dynamischer Segmentierung (wie IDM).
//!
//! Eine freie Verbindung nimmt zuerst ein unbelegtes Segment. Gibt es keins, teilt sie
//! das Segment mit dem groessten Rest in der Mitte und uebernimmt die hintere Haelfte.
//!
//! Pro Segment gibt es drei Positionen:
//! - `committed`: bis hier ist alles auf die Platte geschrieben (fuer Resume)
//! - `cursor`:    bis hier ist alles empfangen (evtl. noch im Puffer)
//! - `end`:       exklusives Ende; kann durch eine Teilung kleiner werden

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub id: u32,
    pub start: u64,
    pub committed: u64,
    pub cursor: u64,
    pub end: u64,
    pub assigned: bool,
}

impl Segment {
    pub fn remaining(&self) -> u64 {
        self.end.saturating_sub(self.cursor)
    }
    pub fn is_done(&self) -> bool {
        self.committed >= self.end
    }
}

/// Auftrag fuer eine Verbindung: lade `[from, end)` in Segment `id`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: u32,
    pub from: u64,
    pub end: u64,
}

/// Teilungspunkte werden auf 4 KiB ausgerichtet (Sektor-/Seitengrenzen).
const ALIGN: u64 = 4096;

#[derive(Clone, Debug)]
pub struct Plan {
    segs: Vec<Segment>,
    next_id: u32,
    total: u64,
    /// Schon vorher geladen
    before: u64,
}

impl Plan {
    /// Neue Datei der Groesse `total`: ein Segment ueber alles.
    pub fn new(total: u64) -> Self {
        Self::from_remaining(total, &[(0, total)])
    }

    /// Fortsetzen: `remaining` sind die noch fehlenden Bereiche `[von, bis)`.
    pub fn from_remaining(total: u64, remaining: &[(u64, u64)]) -> Self {
        let mut segs = Vec::new();
        for (i, &(a, b)) in remaining.iter().filter(|(a, b)| a < b).enumerate() {
            segs.push(Segment { id: i as u32, start: a, committed: a, cursor: a, end: b, assigned: false });
        }
        let next_id = segs.len() as u32;
        let missing: u64 = segs.iter().map(|s| s.end - s.start).sum();
        Self { segs, next_id, total, before: total.saturating_sub(missing) }
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segs
    }

    fn get(&mut self, id: u32) -> &mut Segment {
        self.segs.iter_mut().find(|s| s.id == id).expect("unbekanntes Segment")
    }

    /// Naechster Auftrag fuer eine freie Verbindung, oder `None`, wenn es nichts mehr
    /// lohnendes gibt (Rest kleiner als `2 * min_split`).
    pub fn next_job(&mut self, min_split: u64) -> Option<Job> {
        // 1) unbelegtes, unfertiges Segment (Resume-Luecken, freigegebene Segmente)
        if let Some(s) = self.segs.iter_mut().find(|s| !s.assigned && !s.is_done()) {
            s.assigned = true;
            s.cursor = s.committed;
            return Some(Job { id: s.id, from: s.cursor, end: s.end });
        }
        // 2) groesstes laufendes Segment halbieren
        let min_split = min_split.max(ALIGN);
        let idx = self
            .segs
            .iter()
            .enumerate()
            .filter(|(_, s)| s.assigned && s.remaining() >= 2 * min_split)
            .max_by_key(|(_, s)| s.remaining())
            .map(|(i, _)| i)?;
        let s = &mut self.segs[idx];
        let mut mid = s.cursor + s.remaining() / 2;
        mid = (mid / ALIGN * ALIGN).max(s.cursor + 1);
        let new_end = s.end;
        s.end = mid;
        let id = self.next_id;
        self.next_id += 1;
        self.segs.push(Segment { id, start: mid, committed: mid, cursor: mid, end: new_end, assigned: true });
        Some(Job { id, from: mid, end: new_end })
    }

    /// `n` Bytes ab `cursor` empfangen. Liefert, wie viele davon ins Segment passen
    /// (das Ende kann inzwischen durch eine Teilung geschrumpft sein).
    pub fn receive(&mut self, id: u32, n: u64) -> u64 {
        let s = self.get(id);
        let take = n.min(s.end.saturating_sub(s.cursor));
        s.cursor += take;
        take
    }

    /// Aktuelles Ende des Segments.
    pub fn end_of(&mut self, id: u32) -> u64 {
        self.get(id).end
    }

    /// Bytes bis `pos` sind geschrieben.
    pub fn commit(&mut self, id: u32, pos: u64) {
        let s = self.get(id);
        debug_assert!(pos <= s.cursor && pos <= s.end, "commit hinter cursor/end");
        s.committed = s.committed.max(pos.min(s.end));
    }

    /// Verbindung gibt das Segment ab (Fehler/Abbruch). Nicht geschriebene Daten gelten als verloren.
    pub fn release(&mut self, id: u32) {
        let s = self.get(id);
        s.assigned = false;
        s.cursor = s.committed;
    }

    /// Bis hier ist das Segment geschrieben.
    pub fn committed(&mut self, id: u32) -> u64 {
        self.get(id).committed
    }

    /// Verbindung ist mit dem Segment fertig.
    pub fn finish(&mut self, id: u32) {
        self.get(id).assigned = false;
    }

    /// Noch fehlende Bereiche `[committed, end)` (fuer Checkpoints).
    pub fn remaining(&self) -> Vec<(u64, u64)> {
        let mut v: Vec<_> = self.segs.iter().filter(|s| !s.is_done()).map(|s| (s.committed, s.end)).collect();
        v.sort_unstable();
        v
    }

    /// Bereits geschriebene Bytes, gezaehlt statt aus dem Fehlenden geschlossen.
    pub fn done_bytes(&self) -> u64 {
        self.before + self.segs.iter().map(|s| s.committed - s.start).sum::<u64>()
    }

    /// Jedes Segment fertig und in der Summe genau die ganze Datei: keine Luecke, nichts doppelt.
    pub fn is_complete(&self) -> bool {
        self.segs.iter().all(|s| s.is_done()) && self.done_bytes() == self.total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    /// Alle Bereiche zusammen muessen die Datei genau einmal abdecken.
    fn assert_partition(p: &Plan) {
        let mut v: Vec<(u64, u64)> = p.segments().iter().map(|s| (s.start, s.end)).collect();
        v.sort_unstable();
        let mut pos = v.first().map(|x| x.0).unwrap_or(0);
        for (a, b) in v {
            assert_eq!(a, pos, "Luecke oder Ueberlappung bei {a}");
            assert!(b >= a);
            pos = b;
        }
        assert_eq!(pos, p.total());
    }

    #[test]
    fn acht_verbindungen_ergeben_acht_gleiche_teile() {
        let mut p = Plan::new(64 * MB);
        let jobs: Vec<Job> = (0..8).map(|_| p.next_job(MB).unwrap()).collect();
        assert_partition(&p);
        let mut sizes: Vec<u64> = p.segments().iter().map(|s| s.end - s.start).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, vec![8 * MB; 8]);
        assert_eq!(jobs[0], Job { id: 0, from: 0, end: 64 * MB });
    }

    #[test]
    fn kein_split_unter_mindestgroesse() {
        let mut p = Plan::new(3 * MB);
        assert!(p.next_job(MB).is_some());
        assert!(p.next_job(MB).is_some()); // 3 MB -> 1.5 + 1.5
        assert!(p.next_job(MB).is_none()); // Rest je 1.5 MB < 2 MB
    }

    #[test]
    fn freie_verbindung_hilft_dem_langsamsten() {
        let mut p = Plan::new(16 * MB);
        let a = p.next_job(MB).unwrap();
        let b = p.next_job(MB).unwrap(); // a: [0,8), b: [8,16)
        // b ist schnell fertig, a ist kaum vorangekommen
        p.receive(b.id, 8 * MB);
        p.commit(b.id, 16 * MB);
        p.finish(b.id);
        p.receive(a.id, MB);
        let c = p.next_job(MB).unwrap();
        assert_eq!(c.from, 4 * MB + MB / 2 / ALIGN * ALIGN); // Mitte des Rests von a
        assert_eq!(p.end_of(a.id), c.from);
        assert_partition(&p);
    }

    #[test]
    fn receive_schneidet_am_geschrumpften_ende_ab() {
        let mut p = Plan::new(8 * MB);
        let a = p.next_job(MB).unwrap();
        let _b = p.next_job(MB).unwrap(); // a endet jetzt bei 4 MB
        assert_eq!(p.receive(a.id, 3 * MB), 3 * MB);
        assert_eq!(p.receive(a.id, 3 * MB), MB);
        assert_eq!(p.receive(a.id, 10), 0);
    }

    #[test]
    fn release_und_resume() {
        let mut p = Plan::new(10 * MB);
        let a = p.next_job(MB).unwrap();
        p.receive(a.id, 3 * MB);
        p.commit(a.id, 2 * MB);
        p.release(a.id);
        assert_eq!(p.remaining(), vec![(2 * MB, 10 * MB)]);
        assert_eq!(p.done_bytes(), 2 * MB);
        // gleiche Verbindung oder andere nimmt das Segment ab dem geschriebenen Stand wieder auf
        let again = p.next_job(MB).unwrap();
        assert_eq!(again, Job { id: a.id, from: 2 * MB, end: 10 * MB });

        let r = Plan::from_remaining(10 * MB, &[(2 * MB, 5 * MB), (7 * MB, 10 * MB)]);
        assert_eq!(r.done_bytes(), 4 * MB);
        assert!(!r.is_complete());
    }

    #[test]
    fn komplett_nach_allen_commits() {
        let mut p = Plan::new(4 * MB);
        while let Some(j) = p.next_job(MB) {
            let n = j.end - j.from;
            p.receive(j.id, n);
            p.commit(j.id, j.end);
            p.finish(j.id);
        }
        assert!(p.is_complete());
        assert_eq!(p.done_bytes(), 4 * MB);
        assert!(p.remaining().is_empty());
    }
}
