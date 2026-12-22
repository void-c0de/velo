//! Seiten im Browser und Download-Warteschlange aufeinander abstimmen: Geloeste Links laufen ab.
//! Deshalb kommen sie zuerst dran, und neue Seiten gehen erst auf, wenn Platz ist.

use std::sync::Mutex;
use std::time::Instant;

use velo_core::{Item, Manager, State};

use crate::browser_jobs::{Entry, Job, Slots};
use crate::waiting::blocking;
use crate::{Browser, logbook};

/// Ein geloester Download auf dem Weg in die Liste. Zaehlt mit, bis er wegfaellt.
pub struct Arriving(Browser, Option<String>);

impl Drop for Arriving {
    fn drop(&mut self) {
        let mut all = self.0.lock().unwrap();
        all.arriving -= 1;
        if let Some(at) = all.arriving_names.iter().position(|n| Some(n) == self.1.as_ref()) {
            all.arriving_names.swap_remove(at);
        }
    }
}

/// Wie `Jobs::take`, der Download zaehlt im selben Schritt als unterwegs.
pub fn receive(jobs: &Browser, token: Option<&str>, referer: Option<&str>, name: Option<&str>) -> Option<(Job, Arriving)> {
    let mut all = jobs.lock().unwrap();
    let job = all.take(token, referer, name, Instant::now())?;
    let name = job.wish.filename.clone().or_else(|| name.map(Into::into));
    all.arriving += 1;
    all.arriving_names.extend(name.clone());
    Some((job, Arriving(jobs.clone(), name)))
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
        let (waiting, all_browser) = match (&items, m.ready(&active)) {
            (Ok(items), Ok(ready)) => (
                items.iter().filter(|i| ready.contains(&i.id)).count(),
                !active.is_empty() && active.iter().all(|id| items.iter().any(|i| i.id == *id)),
            ),
            // Liste gerade nicht lesbar: lieber keine Seite zu viel
            _ => (solved.len(), false),
        };
        Slots { free, solved: waiting, all_browser, arriving }
    };
    blocking(look).await.unwrap_or_default()
}

const SOLVED_KEY: &str = "browser-geloest";

/// Nach dem Start: Geloeste aus der letzten Sitzung warten vielleicht noch.
pub fn restore(mgr: &Manager, jobs: &Browser) {
    let saved = mgr.note(SOLVED_KEY).ok().flatten();
    jobs.lock().unwrap().solved = saved.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
}

/// Stellt einen geloesten Download vor alles, was wartet, aber hinter die geloesten, die schon
/// vorn stehen. Die anderen bleiben, wo sie sind: Vielleicht hat der Nutzer sie verschoben.
pub async fn put_first(mgr: &Manager, jobs: &Browser, entry: Entry) {
    // Einer nach dem anderen, sonst rechnet einer mit der alten Reihenfolge
    static ORDER: Mutex<()> = Mutex::new(());
    let (m, jobs) = (mgr.clone(), jobs.clone());
    let work = move || {
        let _one = ORDER.lock().unwrap();
        let known = {
            let mut j = jobs.lock().unwrap();
            j.solved.retain(|e| *e != entry);
            j.solved.push(entry);
            j.solved.clone()
        };
        still_open(&m, &jobs, &known)?;
        let solved = jobs.lock().unwrap().solved.clone();
        m.set_note(SOLVED_KEY, Some(&serde_json::to_string(&solved).expect("Zahlen sind serialisierbar")))?;
        let (_, active) = m.slots();
        let mut queue = m.list()?;
        queue.retain(|i| i.id != entry.0 && !matches!(i.state, State::Done | State::Running) && !active.contains(&i.id));
        queue.sort_by_key(|i| (i.position, i.id));
        let mut at = 0;
        for (n, i) in queue.iter().enumerate() {
            if solved.contains(&(i.id, i.created_at)) {
                at = n + 1;
            } else if i.state == State::Queued {
                break;
            }
        }
        m.reorder(&[entry.0], queue.get(at).map(|i| i.id))
    };
    if let Ok(Err(e)) = blocking(work).await {
        logbook::error("Browser", format!("Reihenfolge nicht geaendert: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    use velo_core::{AddOptions, Settings};
    use velo_testserver::{Config, spawn};

    /// Mit diesem Termin wartet ein Eintrag, ohne dass der Test ihn laedt
    fn in_an_hour() -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64 + 3600
    }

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
        assert_eq!(slots(&mgr, &jobs).await, Slots { free: 1, solved: 0, all_browser: false, arriving: 0 });

        let normal = add("a.bin").await;
        mgr.fill_slots().await;
        let (b, c) = (add("b.bin").await, add("c.bin").await);
        assert_eq!(slots(&mgr, &jobs).await, Slots::default(), "alles mit normalen belegt");

        let (first, second) = (add("d.bin").await, add("e.bin").await);
        put_first(&mgr, &jobs, first).await;
        put_first(&mgr, &jobs, second).await;
        assert_eq!(order(), [first.0, second.0, b.0, c.0]);
        assert_eq!(slots(&mgr, &jobs).await, Slots { free: 0, solved: 2, all_browser: false, arriving: 0 });

        // Ein Platz wird frei: Der erste geloeste laedt, ohne dass es jemand melden muss
        mgr.pause(normal.0).await.unwrap();
        mgr.fill_slots().await;
        assert_eq!(slots(&mgr, &jobs).await, Slots { free: 0, solved: 1, all_browser: true, arriving: 0 });
        // Mehr Plaetze in den Einstellungen, der zweite ist angehalten
        mgr.pause(second.0).await.unwrap();
        mgr.set_settings(Settings { max_parallel: 5, ..mgr.settings() }).await.unwrap();
        mgr.fill_slots().await;
        assert_eq!(slots(&mgr, &jobs).await, Slots { free: 2, solved: 0, all_browser: false, arriving: 0 });
        assert_eq!(jobs.lock().unwrap().solved, [first], "Angehaltenes ist vergessen");
        mgr.remove(first.0, true).await.unwrap();
        assert_eq!(slots(&mgr, &jobs).await, Slots { free: 3, solved: 0, all_browser: false, arriving: 0 });
        mgr.pause_all().await.unwrap();
    }

    #[tokio::test]
    async fn mit_termin_haelt_ein_geloester_niemanden_auf() {
        let srv = spawn(Config::new(1000)).await;
        let dir = tempfile::tempdir().unwrap();
        let mgr = Manager::open(&dir.path().join("velo.db"), Settings::new(dir.path().to_path_buf())).unwrap();
        let jobs = Browser::default();
        let it = mgr.add(&srv.url("/a"), AddOptions { start: true, scheduled_at: Some(in_an_hour()), ..Default::default() }).await.unwrap();
        put_first(&mgr, &jobs, (it.id, it.created_at)).await;
        assert_eq!(slots(&mgr, &jobs).await, Slots { free: 4, solved: 0, all_browser: false, arriving: 0 });
        assert_eq!(jobs.lock().unwrap().solved.len(), 1);
    }

    /// Wartet er auf Platz oder auf seinen Server, startet er auch bei freiem Platz nicht.
    #[tokio::test]
    async fn wer_nicht_starten_kann_haelt_niemanden_auf() {
        let srv = spawn(Config::new(1 << 20)).await;
        // Dort antwortet niemand mehr
        let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        for full in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let settings = Settings { max_parallel: 1, auto_parallel: false, ..Settings::new(dir.path().to_path_buf()) };
            let mgr = Manager::open(&dir.path().join("velo.db"), settings).unwrap();
            mgr.set_free_space(move |_| Some(if full { 0 } else { u64::MAX / 2 }));
            let jobs = Browser::default();
            let url = if full { srv.url("/file") } else { format!("http://{gone}/file") };
            // Mit Termin angelegt: noch ohne Netzzugriff
            let it = mgr.add(&url, AddOptions { start: true, scheduled_at: Some(in_an_hour()), ..Default::default() }).await.unwrap();
            mgr.schedule(it.id, None).await.unwrap();
            put_first(&mgr, &jobs, (it.id, it.created_at)).await;
            mgr.fill_slots().await;
            let now = mgr.get(it.id).unwrap();
            assert!(now.state == State::Queued && now.error.is_some() && now.retry_at.is_none(), "{now:?}");
            assert_eq!(slots(&mgr, &jobs).await, Slots { free: 1, ..Default::default() }, "Laufwerk voll: {full}");
        }
    }

    #[tokio::test]
    async fn geloeste_ueberleben_einen_neustart() {
        let srv = spawn(Config::new(1000)).await;
        let dir = tempfile::tempdir().unwrap();
        let open = || Manager::open(&dir.path().join("velo.db"), Settings::new(dir.path().to_path_buf())).unwrap();
        let add = async |mgr: &Manager, name: &str| {
            let it = mgr.add(&srv.url("/file"), AddOptions { start: true, filename: Some(name.into()), scheduled_at: Some(in_an_hour()), ..Default::default() }).await.unwrap();
            (it.id, it.created_at)
        };
        let mgr = open();
        let (n, a) = (add(&mgr, "n.bin").await, add(&mgr, "a.bin").await);
        put_first(&mgr, &Browser::default(), a).await;
        drop(mgr);

        let (mgr, jobs) = (open(), Browser::default());
        restore(&mgr, &jobs);
        assert_eq!(jobs.lock().unwrap().solved, [a]);
        let b = add(&mgr, "b.bin").await;
        put_first(&mgr, &jobs, b).await;
        let mut items = mgr.list().unwrap();
        items.sort_by_key(|i| i.position);
        assert_eq!(items.iter().map(|i| i.id).collect::<Vec<_>>(), [a.0, b.0, n.0]);
        // Unlesbar: von vorn, ohne Absturz
        mgr.set_note(SOLVED_KEY, Some("kaputt")).unwrap();
        restore(&mgr, &jobs);
        assert_eq!(jobs.lock().unwrap().solved, []);
    }

    #[tokio::test]
    async fn ein_geloester_verschiebt_nur_sich_selbst() {
        let srv = spawn(Config::new(1000)).await;
        let dir = tempfile::tempdir().unwrap();
        let mgr = Manager::open(&dir.path().join("velo.db"), Settings::new(dir.path().to_path_buf())).unwrap();
        let jobs = Browser::default();
        let add = async |name: &str| {
            let it = mgr.add(&srv.url("/file"), AddOptions { start: true, filename: Some(name.into()), scheduled_at: Some(in_an_hour()), ..Default::default() }).await.unwrap();
            (it.id, it.created_at)
        };
        let order = || {
            let mut items = mgr.list().unwrap();
            items.sort_by_key(|i| i.position);
            items.iter().map(|i| i.id).collect::<Vec<_>>()
        };
        let (n, a) = (add("n.bin").await, add("a.bin").await);
        put_first(&mgr, &jobs, a).await;
        assert_eq!(order(), [a.0, n.0]);
        // Der Nutzer will zuerst den normalen
        mgr.reorder(&[a.0], None).unwrap();
        let b = add("b.bin").await;
        put_first(&mgr, &jobs, b).await;
        assert_eq!(order(), [b.0, n.0, a.0]);
        // Von Hand getauscht, Angehaltenes dazwischen stoert nicht
        mgr.reorder(&[a.0], Some(n.0)).unwrap();
        let p = add("p.bin").await;
        mgr.pause(p.0).await.unwrap();
        mgr.reorder(&[p.0], Some(a.0)).unwrap();
        let c = add("c.bin").await;
        put_first(&mgr, &jobs, c).await;
        assert_eq!(order(), [b.0, p.0, a.0, c.0, n.0]);
    }

    #[tokio::test]
    async fn neben_normalen_downloads_darf_eine_seite_offen_sein() {
        let srv = spawn(Config { throttle_bps: Some(50_000), ..Config::new(20_000_000) }).await;
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings { max_parallel: 2, auto_parallel: false, ..Settings::new(dir.path().to_path_buf()) };
        let mgr = Manager::open(&dir.path().join("velo.db"), settings).unwrap();
        let jobs = Browser::default();
        for (name, solved, page) in [("a.bin", true, true), ("b.bin", false, true)] {
            let it = mgr.add(&srv.url("/file"), AddOptions { start: true, filename: Some(name.into()), ..Default::default() }).await.unwrap();
            if solved {
                put_first(&mgr, &jobs, (it.id, it.created_at)).await;
            }
            mgr.fill_slots().await;
            let now = slots(&mgr, &jobs).await;
            let mut j = crate::browser_jobs::Jobs::default();
            j.add_wish("https://hoster.example/datei", Default::default(), Instant::now()).unwrap();
            assert_eq!(j.next_page(Instant::now(), true, now).is_some(), page, "{name}: {now:?}");
        }
        mgr.pause_all().await.unwrap();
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

    /// Danach richtet sich, ob ein Archiv schon vollstaendig ist.
    #[test]
    fn dateiname_ist_erwartet_bis_er_in_der_liste_steht() {
        let jobs = Browser::default();
        let (t, page) = (Instant::now(), "https://hoster.example/datei");
        let expected = || jobs.lock().unwrap().expected();
        let wish = crate::browser_jobs::Wish { filename: Some("a.part2.rar".into()), ..Default::default() };
        jobs.lock().unwrap().add_wish(page, wish, t).unwrap();
        assert_eq!(expected(), ["a.part2.rar"]);
        let url = jobs.lock().unwrap().next_to_open(t, true).unwrap();
        let token = url.rsplit_once("velo-job=").unwrap().1;
        assert!(jobs.lock().unwrap().event(token, "claim", t));
        let (_, arriving) = receive(&jobs, Some(token), None, None).unwrap();
        assert_eq!(expected(), ["a.part2.rar"], "noch nicht in der Liste");
        drop(arriving);
        assert!(expected().is_empty());
    }
}
