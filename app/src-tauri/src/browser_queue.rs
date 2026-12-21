//! Seiten im Browser und Download-Warteschlange aufeinander abstimmen: Geloeste Links laufen ab.
//! Deshalb kommen sie zuerst dran, und neue Seiten gehen erst auf, wenn Platz ist.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use velo_core::{Item, Manager, State};

use crate::browser_jobs::{Entry, Job, Slots};
use crate::waiting::blocking;
use crate::{Browser, logbook};

/// Ein geloester Download auf dem Weg in die Liste. Zaehlt mit, bis er wegfaellt.
pub struct Arriving(Browser);

impl Drop for Arriving {
    fn drop(&mut self) {
        self.0.lock().unwrap().arriving -= 1;
    }
}

/// Wie `Jobs::take`, der Download zaehlt im selben Schritt als unterwegs.
pub fn receive(jobs: &Browser, token: Option<&str>, referer: Option<&str>, name: Option<&str>) -> Option<(Job, Arriving)> {
    let mut all = jobs.lock().unwrap();
    let job = all.take(token, referer, name, Instant::now())?;
    all.arriving += 1;
    Some((job, Arriving(jobs.clone())))
}

/// Eintraege, die noch warten oder laden. Alle anderen vergisst die Merkliste.
fn still_open(mgr: &Manager, jobs: &Browser, solved: &[Entry]) -> velo_core::Result<Vec<Item>> {
    if solved.is_empty() {
        return Ok(vec![]);
    }
    let mut items = mgr.list()?;
    items.retain(|i| matches!(i.state, State::Queued | State::Running) && solved.contains(&(i.id, i.created_at)));
    let open = |e: &Entry| items.iter().any(|i| (i.id, i.created_at) == *e);
    jobs.lock().unwrap().solved.retain(|e| open(e) || !solved.contains(e));
    Ok(items)
}

/// Stand der Download-Plaetze fuer `Jobs::next_page`.
pub async fn slots(mgr: &Manager, jobs: &Browser) -> Slots {
    let (m, jobs) = (mgr.clone(), jobs.clone());
    let look = move || {
        let (solved, arriving) = {
            let j = jobs.lock().unwrap();
            (j.solved.clone(), j.arriving)
        };
        let items = still_open(&m, &jobs, &solved);
        let (free, active) = m.slots();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
        // Mit Termin oder Wartezeit braucht er jetzt keinen Platz
        let waits = |i: &&Item| {
            i.state == State::Queued && !active.contains(&i.id) && [i.retry_at, i.scheduled_at].iter().flatten().all(|at| *at <= now)
        };
        let (waiting, loading) = match &items {
            Ok(items) => (items.iter().filter(waits).count(), items.iter().any(|i| active.contains(&i.id))),
            // Liste gerade nicht lesbar: lieber keine Seite zu viel
            Err(_) => (solved.len(), false),
        };
        Slots { free, solved: waiting, loading, arriving }
    };
    blocking(look).await.unwrap_or_default()
}

/// Stellt einen geloesten Download vor alles, was wartet, aber hinter die frueher geloesten.
pub async fn put_first(mgr: &Manager, jobs: &Browser, entry: Entry) {
    let (m, jobs) = (mgr.clone(), jobs.clone());
    let work = move || {
        let solved = {
            let mut j = jobs.lock().unwrap();
            j.solved.retain(|e| *e != entry);
            j.solved.push(entry);
            j.solved.clone()
        };
        let open = still_open(&m, &jobs, &solved)?;
        let ids: Vec<i64> = solved.iter().map(|e| e.0).filter(|id| open.iter().any(|i| i.id == *id)).collect();
        // Eine Nummer 0 gibt es nicht: ganz nach vorn
        m.reorder(&ids, Some(0))
    };
    if let Ok(Err(e)) = blocking(work).await {
        logbook::error("Browser", format!("Reihenfolge nicht geaendert: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velo_core::{AddOptions, Settings};
    use velo_testserver::{Config, spawn};

    #[tokio::test]
    async fn geloeste_kommen_zuerst_und_belegen_einen_platz() {
        let srv = spawn(Config { throttle_bps: Some(50_000), ..Config::new(20_000_000) }).await;
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings { max_parallel: 1, auto_parallel: false, ..Settings::new(dir.path().to_path_buf()) };
        let mgr = Manager::open(&dir.path().join("velo.db"), settings).unwrap();
        let jobs = Browser::default();
        let add = async |name: &str| {
            let opts = AddOptions { start: true, filename: Some(name.into()), ..Default::default() };
            let it = mgr.add(&srv.url("/file"), opts).await.unwrap();
            (it.id, it.created_at)
        };
        let order = || {
            let mut items = mgr.list().unwrap();
            items.retain(|i| i.state == State::Queued);
            items.sort_by_key(|i| i.position);
            items.iter().map(|i| i.id).collect::<Vec<_>>()
        };
        assert_eq!(slots(&mgr, &jobs).await, Slots { free: 1, solved: 0, loading: false, arriving: 0 });

        let normal = add("a.bin").await;
        mgr.fill_slots().await;
        let (b, c) = (add("b.bin").await, add("c.bin").await);
        assert_eq!(slots(&mgr, &jobs).await, Slots::default(), "alles mit normalen belegt");

        let (first, second) = (add("d.bin").await, add("e.bin").await);
        put_first(&mgr, &jobs, first).await;
        put_first(&mgr, &jobs, second).await;
        assert_eq!(order(), [first.0, second.0, b.0, c.0]);
        assert_eq!(slots(&mgr, &jobs).await, Slots { free: 0, solved: 2, loading: false, arriving: 0 });

        // Ein Platz wird frei: Der erste geloeste laedt, ohne dass es jemand melden muss
        mgr.pause(normal.0).await.unwrap();
        mgr.fill_slots().await;
        assert_eq!(slots(&mgr, &jobs).await, Slots { free: 0, solved: 1, loading: true, arriving: 0 });
        // Mehr Plaetze in den Einstellungen, der zweite ist angehalten
        mgr.pause(second.0).await.unwrap();
        mgr.set_settings(Settings { max_parallel: 5, ..mgr.settings() }).await.unwrap();
        mgr.fill_slots().await;
        assert_eq!(slots(&mgr, &jobs).await, Slots { free: 2, solved: 0, loading: true, arriving: 0 });
        assert_eq!(jobs.lock().unwrap().solved, [first], "Angehaltenes ist vergessen");
        mgr.remove(first.0, true).await.unwrap();
        assert_eq!(slots(&mgr, &jobs).await, Slots { free: 3, solved: 0, loading: false, arriving: 0 });
        mgr.pause_all().await.unwrap();
    }

    #[tokio::test]
    async fn mit_termin_haelt_ein_geloester_niemanden_auf() {
        let srv = spawn(Config::new(1000)).await;
        let dir = tempfile::tempdir().unwrap();
        let mgr = Manager::open(&dir.path().join("velo.db"), Settings::new(dir.path().to_path_buf())).unwrap();
        let jobs = Browser::default();
        let later = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64 + 3600;
        let it = mgr.add(&srv.url("/a"), AddOptions { start: true, scheduled_at: Some(later), ..Default::default() }).await.unwrap();
        put_first(&mgr, &jobs, (it.id, it.created_at)).await;
        assert_eq!(slots(&mgr, &jobs).await, Slots { free: 4, solved: 0, loading: false, arriving: 0 });
        assert_eq!(jobs.lock().unwrap().solved.len(), 1);
    }

    #[test]
    fn unterwegs_zaehlt_bis_zum_eintrag() {
        let jobs = Browser::default();
        let (t, page) = (Instant::now(), "https://hoster.example/datei");
        let token = {
            let mut j = jobs.lock().unwrap();
            j.add_wish(page, Default::default(), t).unwrap();
            let url = j.next_to_open(t, true).unwrap();
            let token = url.rsplit_once("velo-job=").unwrap().1.to_string();
            assert!(j.event(&token, "claim", t));
            token
        };
        assert!(receive(&jobs, None, None, None).is_none());
        assert_eq!(jobs.lock().unwrap().arriving, 0);
        let (job, arriving) = receive(&jobs, Some(&token), None, None).unwrap();
        assert_eq!((job.url.as_str(), jobs.lock().unwrap().arriving), (page, 1));
        drop(arriving);
        assert_eq!(jobs.lock().unwrap().arriving, 0);
    }
}
