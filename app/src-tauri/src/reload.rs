//! „Neu laden“: alles von vorn. Kam ein Download ueber den Browser, holt der auch den frischen
//! Link, denn der alte ist meist abgelaufen. Bis dahin bleibt der bisherige Stand liegen.
//!
//! Auffrischen: Ist ein Link mitten im Laden abgelaufen, macht der frische dort weiter. Seiten, die
//! Velo selbst geoeffnet hatte, oeffnet es wieder. Auf anderen klickt nur der Nutzer.

use std::path::Path;
use std::time::Instant;

use tauri::{Emitter as _, State};
use tauri_plugin_opener::OpenerExt;
use url::Url;
use velo_core::{Item, Manager};

use crate::browser_jobs::{Job, Status, Wish, site};
use crate::waiting::{blocking, net_guard};
use crate::archive_queue::Queue;
use crate::{AppState, Browser, Res, err, logbook, pump_browser};

/// Wie viele davon erst der Browser holen muss.
#[tauri::command]
pub async fn reload_items(app: tauri::AppHandle, s: State<'_, AppState>, archives: State<'_, Queue>, ids: Vec<i64>) -> Res<usize> {
    archives.none_reading(&ids)?;
    let m = s.mgr.clone();
    let (direct, pages) = blocking(move || split(&m, &ids)).await??;
    if !pages.is_empty() {
        net_guard(&s.mgr).await?;
        to_browser(&s.mgr, &s.browser, &pages).await?;
        pump_browser(&app, &s.mgr, &s.browser).await;
    }
    if !direct.is_empty() {
        s.mgr.redownload_items(&direct).await.map_err(err)?;
    }
    Ok(pages.len())
}

type Pages = Vec<(Item, String)>;

/// Was Velo selbst laedt, und was mit seiner Seite in den Browser muss. Entferntes faellt weg.
fn split(mgr: &Manager, ids: &[i64]) -> Res<(Vec<i64>, Pages)> {
    let (mut direct, mut pages) = (Vec::new(), Pages::new());
    for it in mgr.list().map_err(err)?.into_iter().filter(|i| ids.contains(&i.id)) {
        match mgr.browser_page(it.id).map_err(err)? {
            Some(page) => pages.push((it, page)),
            None => direct.push(it.id),
        }
    }
    Ok((direct, pages))
}

/// Haelt die Eintraege an und stellt ihre Seiten beim Browser an.
async fn to_browser(mgr: &Manager, jobs: &Browser, pages: &Pages) -> Res<()> {
    let ids: Vec<i64> = pages.iter().map(|(it, _)| it.id).collect();
    mgr.pause_items(&ids).await.map_err(err)?;
    for (it, page) in pages {
        let wish = Wish { filename: Some(it.filename.clone()), entry: Some(it.id), ..Default::default() };
        jobs.lock().unwrap().add_wish(page, wish, Instant::now())?;
        mgr.set_page(it.id, page).map_err(err)?;
    }
    Ok(())
}

/// Stellt abgelaufene Downloads wieder beim Browser an und haelt ihre Meldungen aktuell.
/// `true`, wenn sich etwas geaendert hat.
pub fn ask_browser(mgr: &Manager, jobs: &Browser) -> Res<bool> {
    let stale = mgr.take_stale();
    for &(id, quiet) in &stale {
        // Inzwischen entfernt
        let (Ok(it), Ok(Some(page))) = (mgr.get(id), mgr.browser_page(id)) else { continue };
        let wish = Wish { filename: Some(it.filename), entry: Some(id), go_on: true, ..Default::default() };
        if let Err(e) = jobs.lock().unwrap().renew(&page, wish, quiet, Instant::now()) {
            logbook::error("Browser", e);
        }
    }
    let dropped = drop_unwanted(mgr, jobs, false)?;
    let asked = jobs.lock().unwrap().entries();
    Ok(mgr.browser_works_on(&asked).map_err(err)? || dropped || !stale.is_empty())
}

/// So viele Seiten gehen auf einmal auf
const MAX_PAGES: usize = 2;

/// Was Velo selbst fortsetzt, welche Seiten der Nutzer dafuer braucht, und wie viele Eintraege
/// auf weitere Seiten warten.
fn split_click(mgr: &Manager, ids: &[i64]) -> Res<(Vec<i64>, Vec<String>, usize)> {
    let (mut own, mut pages, mut more) = (ids.to_vec(), Vec::new(), 0);
    for (it, page) in mgr.to_click().map_err(err)? {
        if ids.contains(&it.id) {
            own.retain(|id| *id != it.id);
            if pages.contains(&page) {
                continue;
            }
            if pages.len() < MAX_PAGES {
                pages.push(page);
            } else {
                more += 1;
            }
        }
    }
    Ok((own, pages, more))
}

/// „Fortsetzen“: Eintraege, die auf einen Klick des Nutzers warten, brauchen ihre Seite.
/// `now`: startet sofort und verdraengt, sonst stellen sich alle an.
pub async fn resume(app: &tauri::AppHandle, mgr: &Manager, ids: &[i64], now: bool) -> Res<()> {
    let open = |page: &str| {
        app.opener().open_url(page, None::<&str>).map_err(|e| {
            logbook::error("Browser", format!("Seite laesst sich nicht oeffnen: {e}"));
            "Dieser Link lässt sich nicht im Browser öffnen.".to_string()
        })
    };
    if let Some(text) = resume_with(mgr, ids, now, open).await? {
        let _ = app.emit("velo://notice", serde_json::json!({ "kind": "info", "text": text }));
    }
    Ok(())
}

/// Hinweis fuer den Nutzer, wenn er jetzt klicken muss.
async fn resume_with(mgr: &Manager, ids: &[i64], now: bool, open: impl Fn(&str) -> Res<()>) -> Res<Option<String>> {
    let (m, all) = (mgr.clone(), ids.to_vec());
    let (own, pages, more) = blocking(move || split_click(&m, &all)).await??;
    // Zuerst: Eine Seite, die nicht aufgeht, haelt die anderen nicht auf
    match own[..] {
        [id] if now => mgr.resume(id).await,
        _ => mgr.resume_items(&own).await,
    }
    .map_err(err)?;
    if pages.is_empty() {
        return Ok(None);
    }
    net_guard(mgr).await?;
    pages.iter().try_for_each(|p| open(p))?;
    Ok(Some(match more {
        0 => "Klicke den Download auf der geöffneten Seite noch einmal an. Velo lädt dann weiter.".into(),
        n => format!("Klicke die Downloads auf den geöffneten Seiten noch einmal an. Danach noch einmal „Fortsetzen“, es warten weitere ({n})."),
    }))
}

/// Verwirft Auftraege abgelaufener Downloads, die es nicht mehr gibt oder die auf anderem Weg
/// weiterladen, mit `paused` auch die der
/// angehaltenen. Ist der Tab schon offen, bleibt der Auftrag: Was von dort kommt, gehoert dazu.
/// „Neu laden“ hat der Nutzer selbst verlangt. `true`, wenn sich etwas geaendert hat.
pub fn drop_unwanted(mgr: &Manager, jobs: &Browser, paused: bool) -> Res<bool> {
    let idle = jobs.lock().unwrap().idle_refreshes();
    if idle.is_empty() {
        return Ok(false);
    }
    let items = mgr.list().map_err(err)?;
    let served = mgr.need_no_link().map_err(err)?;
    let mut changed = false;
    for job in idle {
        let halted = |i: &Item| i.state == velo_core::State::Paused && i.error.is_none();
        let gone = match items.iter().find(|i| Some(i.id) == job.wish.entry) {
            Some(i) if paused && halted(i) || served.contains(&i.id) => true,
            Some(_) => waiting_entry(mgr, &job).is_none(),
            None => true,
        };
        if gone {
            jobs.lock().unwrap().remove(&job.token);
            changed = true;
        }
    }
    Ok(changed)
}

/// Hat der Nutzer selbst geklickt? Dann ist nur vermutet, dass der Download zu diesem abgelaufenen
/// Eintrag gehoert.
pub fn is_guess(job: &Job, token: Option<&str>) -> bool {
    job.wish.go_on && (token != Some(&job.token) || job.status == Status::Manual)
}

/// Laedt den Eintrag des Auftrags weiter, wenn Name oder Groesse passen. Sonst wartet der Auftrag
/// weiter, und der Download ist ein ganz normaler neuer.
pub async fn take_guess(
    mgr: &Manager,
    jobs: &Browser,
    job: Job,
    url: &str,
    headers: &[(String, String)],
    name: Option<&str>,
    target: Option<&Path>,
) -> Option<Item> {
    let id = waiting_entry(mgr, &job)?;
    let here = target.is_none_or(|t| mgr.get(id).is_ok_and(|it| t == Path::new(&it.path)));
    let found = if here { mgr.refresh_any(&[id], url, headers, name).await } else { Ok(None) };
    let found = found.unwrap_or_else(|e| {
        logbook::info("Browser", format!("Kein frischer Link: {e}"));
        None
    });
    // Auch solange offen ist, ob die Datei passt. Laedt der Eintrag, faellt der Auftrag von selbst weg.
    if found.is_none() || mgr.is_unsure(id) {
        jobs.lock().unwrap().put_back(job);
    }
    found
}

/// Der Nutzer hat selbst geklickt: Wartet ein Eintrag von derselben Seite auf genau diese Datei?
/// `target`: soll eine bestimmte Datei ersetzen, dann zaehlt nur deren Eintrag.
pub async fn go_on_with(
    mgr: &Manager,
    url: &str,
    headers: &[(String, String)],
    name: Option<&str>,
    page: Option<&str>,
    target: Option<&Path>,
) -> velo_core::Result<Option<Item>> {
    let from = |p: &str| Url::parse(p).ok().map(|u| site(&u));
    let referer = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("referer")).map(|(_, v)| v.as_str());
    let Some(here) = page.or(referer).and_then(from) else { return Ok(None) };
    let mut ids = Vec::new();
    for (it, page) in mgr.to_click()? {
        if from(&page).as_ref() == Some(&here) && target.is_none_or(|t| t == Path::new(&it.path)) {
            ids.push(it.id);
        }
    }
    if ids.is_empty() {
        return Ok(None);
    }
    let found = mgr.refresh_any(&ids, url, headers, name).await?;
    if let Some(it) = &found {
        remember_click(mgr, it.id, url, page);
    }
    Ok(found)
}

/// Auch der frische Link laeuft wieder ab: Woher kam er?
pub fn remember_click(mgr: &Manager, id: i64, url: &str, page: Option<&str>) {
    if let Some(page) = page.and_then(clean_page)
        && let Err(e) = mgr.note_click(id, url, &page)
    {
        logbook::error("Browser", format!("Seite nicht gemerkt: {e}"));
    }
}

/// Eintrag, der auf diesen Auftrag wartet. Nummern entfernter Eintraege werden neu vergeben,
/// deshalb muss auch die Seite noch stimmen.
pub fn waiting_entry(mgr: &Manager, job: &Job) -> Option<i64> {
    let id = job.wish.entry?;
    let page = mgr.browser_page(id).ok()??;
    (Url::parse(&page).ok()? == job.url).then_some(id)
}

/// Merkt sich, woher ein Download aus dem Browser kam. Nur die Seite eines Auftrags darf Velo
/// spaeter wieder selbst durchklicken, die vom Klick des Nutzers (`page`) steht getrennt davon.
pub fn remember_page(mgr: &Manager, id: i64, job: Option<&Job>, page: Option<&str>) -> velo_core::Result<()> {
    match (job, page.and_then(clean_page)) {
        (Some(job), _) => mgr.set_page(id, job.url.as_str()),
        // Derselbe Klick noch einmal, waehrend offen ist, ob er zum Eintrag gehoert
        (None, Some(page)) if mgr.is_unsure(id) => mgr.note_click(id, "", &page),
        (None, Some(page)) => mgr.set_click_page(id, &page),
        (None, None) => Ok(()),
    }
}

/// Nur Webseiten, ohne Zugangsdaten und ohne Kennung eines Auftrags.
fn clean_page(page: &str) -> Option<String> {
    let mut url = Url::parse(page).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    if let Some(at) = url.fragment().and_then(|f| f.rfind("velo-job=")) {
        let rest = url.fragment().map(|f| f[..at].trim_end_matches('&').to_string());
        url.set_fragment(rest.as_deref().filter(|r| !r.is_empty()));
    }
    Some(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use velo_core::{AddOptions, Settings, State};
    use std::sync::atomic::Ordering::SeqCst;
    use velo_testserver::{Config, Page, TestServer, expected_sha256, sha256_file, spawn, spawn_pages};

    #[tokio::test]
    async fn browser_downloads_gehen_wieder_ueber_den_browser() {
        let srv = spawn_pages(vec![Page::file("/a", "a.bin", b"a"), Page::file("/b", "b.bin", b"b")]).await;
        let dir = tempfile::tempdir().unwrap();
        let mgr = Manager::open(&dir.path().join("velo.db"), Settings::new(dir.path().to_path_buf())).unwrap();
        let still = AddOptions::default;
        let a = mgr.add(&srv.url("/a"), still()).await.unwrap();
        let b = mgr.add(&srv.url("/b"), AddOptions { start: true, ..still() }).await.unwrap();
        let page = "https://hoster.example/datei";
        mgr.set_page(b.id, page).unwrap();

        let (direct, pages) = split(&mgr, &[a.id, b.id, 99]).unwrap();
        assert_eq!(direct, [a.id]);
        assert_eq!(pages.iter().map(|(it, p)| (it.id, p.as_str())).collect::<Vec<_>>(), [(b.id, page)]);

        let jobs = Browser::default();
        to_browser(&mgr, &jobs, &pages).await.unwrap();
        assert!(matches!(mgr.get(b.id).unwrap().state, State::Paused | State::Done), "laedt nicht nebenher weiter");
        let job = {
            let mut j = jobs.lock().unwrap();
            let url = j.next_to_open(Instant::now(), true).unwrap();
            let token = url.rsplit_once("velo-job=").unwrap().1.to_string();
            assert!(j.event(&token, "claim", Instant::now()));
            j.finish(&token).unwrap()
        };
        assert_eq!(job.wish.filename.as_deref(), Some("b.bin"));
        assert_eq!(waiting_entry(&mgr, &job), Some(b.id));

        // Eintrag entfernt, seine Nummer gehoert jetzt einem anderen Download
        mgr.remove(b.id, true).await.unwrap();
        assert_eq!(waiting_entry(&mgr, &job), None);
        let other = mgr.add(&srv.url("/a"), still()).await.unwrap();
        assert_eq!(other.id, b.id);
        assert_eq!(waiting_entry(&mgr, &job), None);
    }

    #[tokio::test]
    async fn seite_des_klicks_laedt_weiter_direkt() {
        let srv = spawn_pages(vec![Page::file("/a", "a.bin", b"a"), Page::file("/b", "b.bin", b"b")]).await;
        let dir = tempfile::tempdir().unwrap();
        let mgr = Manager::open(&dir.path().join("velo.db"), Settings::new(dir.path().to_path_buf())).unwrap();
        let a = mgr.add(&srv.url("/a"), AddOptions::default()).await.unwrap();
        let b = mgr.add(&srv.url("/b"), AddOptions::default()).await.unwrap();
        let list = "https://forum.example/liste?s=2";

        remember_page(&mgr, a.id, None, Some(list)).unwrap();
        assert_eq!(mgr.click_page(a.id).unwrap().as_deref(), Some(list));
        assert_eq!(mgr.browser_page(a.id).unwrap(), None, "Velo darf dort nie selbst klicken");

        // Velo hat die Seite selbst geoeffnet: die des Auftrags zaehlt
        let mut jobs = crate::browser_jobs::Jobs::default();
        jobs.add_wish("https://hoster.example/datei", Wish::default(), Instant::now()).unwrap();
        let url = jobs.next_to_open(Instant::now(), true).unwrap();
        let token = url.rsplit_once("velo-job=").unwrap().1;
        assert!(jobs.event(token, "claim", Instant::now()));
        let job = jobs.finish(token).unwrap();
        remember_page(&mgr, b.id, Some(&job), Some(list)).unwrap();
        assert_eq!(mgr.browser_page(b.id).unwrap().as_deref(), Some("https://hoster.example/datei"));
        assert_eq!(mgr.click_page(b.id).unwrap(), None);

        let (direct, pages) = split(&mgr, &[a.id, b.id]).unwrap();
        assert_eq!((direct, pages.len(), pages[0].0.id), (vec![a.id], 1, b.id));

        // Ohne Angabe (privates Fenster, aeltere Erweiterung) bleibt die bekannte Seite stehen
        remember_page(&mgr, a.id, None, None).unwrap();
        assert_eq!(mgr.click_page(a.id).unwrap().as_deref(), Some(list));
    }

    const MB: u64 = 1 << 20;

    fn config(bytes: u64) -> Config {
        Config { link_bytes: Some(bytes), throttle_bps: Some(2 * MB), ..Config::new(8 * MB) }
    }

    async fn until(what: impl Fn() -> bool) {
        for _ in 0..6000 {
            if what() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("dauert zu lange");
    }

    /// Eintraege, deren Link nach gut der Haelfte ablaeuft
    async fn expired(srv: &TestServer, dir: &Path, names: &[&str], page: impl Fn(&Manager, i64)) -> (Manager, Vec<Item>) {
        let set = Settings { auto_parallel: false, ..Settings::new(dir.to_path_buf()) };
        let mgr = Manager::open(&dir.join("velo.db"), set).unwrap();
        let mut ids = Vec::new();
        for name in names {
            let opts = AddOptions { start: true, filename: Some(name.to_string()), ..Default::default() };
            let it = mgr.add(&srv.url(&format!("/file?link={name}")), opts).await.unwrap();
            page(&mgr, it.id);
            ids.push(it.id);
        }
        for &id in &ids {
            until(|| {
                mgr.tick(false);
                let it = mgr.get(id).unwrap();
                it.state == State::Paused && it.done > 2 * MB
            })
            .await;
        }
        let items = ids.iter().map(|id| mgr.get(*id).unwrap()).collect();
        (mgr, items)
    }

    async fn finished(mgr: &Manager, id: i64) {
        until(|| {
            mgr.tick(false);
            mgr.get(id).unwrap().state == State::Done
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn abgelaufener_link_geht_von_selbst_wieder_zum_browser() {
        let srv = spawn(config(5 * MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let page = "https://hoster.example/datei";
        let (mgr, items) = expired(&srv, dir.path(), &["a.bin"], |m, id| m.set_page(id, page).unwrap()).await;
        let id = items[0].id;

        let jobs = Browser::default();
        assert!(ask_browser(&mgr, &jobs).unwrap());
        assert!(!ask_browser(&mgr, &jobs).unwrap(), "nur einmal");
        assert!(mgr.get(id).unwrap().error.unwrap().contains("wartet auf einen frischen"));
        let job = {
            let mut j = jobs.lock().unwrap();
            assert!(j.next_to_open(Instant::now(), false).is_none(), "ohne VPN geht nichts auf");
            let url = j.next_to_open(Instant::now(), true).unwrap();
            assert!(url.starts_with(page));
            let token = url.rsplit_once("velo-job=").unwrap().1.to_string();
            assert!(j.event(&token, "claim", Instant::now()));
            j.finish(&token).unwrap()
        };
        assert!(job.wish.go_on);
        assert_eq!(waiting_entry(&mgr, &job), Some(id));

        // Abgebrochen: Der Eintrag sagt, wie es weitergeht
        assert!(ask_browser(&mgr, &jobs).unwrap());
        assert!(mgr.get(id).unwrap().error.unwrap().contains("Mit „Fortsetzen“"));
        // Entfernte Eintraege machen keine Muehe
        mgr.resume(id).await.unwrap();
        until(|| {
            mgr.tick(false);
            mgr.get(id).unwrap().state == State::Paused && mgr.has_stale()
        })
        .await;
        mgr.remove(id, true).await.unwrap();
        assert!(!ask_browser(&mgr, &jobs).unwrap());
        assert!(jobs.lock().unwrap().views().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn klick_des_nutzers_setzt_den_passenden_eintrag_fort() {
        let srv = spawn(config(5 * MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let list = "https://forum.example/liste";
        let (mgr, items) = expired(&srv, dir.path(), &["a.bin", "b.bin"], |m, id| m.set_click_page(id, list).unwrap()).await;
        let (a, b) = (&items[0], &items[1]);

        // „Fortsetzen“ oeffnet die Seite einmal, der Rest geht den normalen Weg
        assert_eq!(split_click(&mgr, &[a.id, b.id, 99]).unwrap(), (vec![99], vec![list.to_string()], 0));
        assert_eq!(split_click(&mgr, &[99]).unwrap(), (vec![99], vec![], 0));
        assert!(!ask_browser(&mgr, &Browser::default()).unwrap(), "Velo klickt dort nie selbst");

        srv.set(Config::new(8 * MB));
        let url = srv.url("/file?link=neu");
        let go = |name, page, target| go_on_with(&mgr, &url, &[], name, page, target);
        assert!(go(Some("b.bin"), None, None).await.unwrap().is_none(), "Seite unbekannt");
        assert!(go(Some("b.bin"), Some("https://andere.example/"), None).await.unwrap().is_none());
        assert!(go(Some("c.bin"), Some(list), None).await.unwrap().is_none(), "beide gleich gross");
        let other = dir.path().join("fremd.bin");
        assert!(go(Some("b.bin"), Some(list), Some(&other)).await.unwrap().is_none(), "ersetzt eine andere Datei");
        assert!([a, b].iter().all(|i| mgr.get(i.id).unwrap().state == State::Paused));

        let before = srv.stats.bytes_sent.load(SeqCst);
        let it = go(Some("b.bin"), Some("https://www.forum.example/thema/2"), Some(Path::new(&b.path))).await.unwrap().unwrap();
        assert_eq!(it.id, b.id);
        finished(&mgr, b.id).await;
        assert_eq!(sha256_file(Path::new(&b.path)), expected_sha256(8 * MB));
        assert!(srv.stats.bytes_sent.load(SeqCst) - before < 7 * MB, "von vorn geladen");

        // Jetzt ist die Groesse eindeutig. Der Browser nennt die Seite nur als Referer.
        let headers = [("Referer".to_string(), list.to_string())];
        let it = go_on_with(&mgr, &url, &headers, Some("c.bin"), None, None).await.unwrap().unwrap();
        assert_eq!(it.id, a.id);
        finished(&mgr, a.id).await;
        assert_eq!(sha256_file(Path::new(&a.path)), expected_sha256(8 * MB));
    }

    /// Oeffnet die naechste Seite und meldet sie an.
    fn claim(jobs: &Browser) -> String {
        let mut j = jobs.lock().unwrap();
        let url = j.next_to_open(Instant::now(), true).unwrap();
        let token = url.rsplit_once("velo-job=").unwrap().1.to_string();
        assert!(j.event(&token, "claim", Instant::now()));
        token
    }

    fn count(jobs: &Browser) -> usize {
        jobs.lock().unwrap().views().len()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn entfernte_und_angehaltene_brauchen_den_browser_nicht_mehr() {
        let srv = spawn(config(5 * MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let names = ["a.bin", "b.bin", "c.bin"];
        let page = |m: &Manager, id| m.set_page(id, &format!("https://hoster{id}.example/datei")).unwrap();
        let (mgr, items) = expired(&srv, dir.path(), &names, page).await;
        let jobs = Browser::default();
        ask_browser(&mgr, &jobs).unwrap();
        // „Neu laden“ hat der Nutzer selbst verlangt
        let wish = Wish { entry: Some(items[0].id), ..Default::default() };
        jobs.lock().unwrap().add_wish("https://selbst.example/", wish, Instant::now()).unwrap();
        assert!(!drop_unwanted(&mgr, &jobs, true).unwrap());
        assert_eq!(count(&jobs), 4);

        // Der Tab ist schon offen: Sein Download gehoert noch zum Auftrag
        // Welcher Link zuerst ablief, ist Zufall
        let first = jobs.lock().unwrap().entries()[0];
        let token = claim(&jobs);
        let other = items.iter().find(|i| i.id != first).unwrap().id;
        for id in [first, other] {
            mgr.remove(id, true).await.unwrap();
        }
        assert!(drop_unwanted(&mgr, &jobs, false).unwrap());
        assert_eq!(count(&jobs), 3);
        assert!(jobs.lock().unwrap().event(&token, "stuck", Instant::now()));
        ask_browser(&mgr, &jobs).unwrap();
        assert_eq!(count(&jobs), 2, "von selbst kommt dort nichts mehr");

        mgr.pause_all().await.unwrap();
        assert!(!drop_unwanted(&mgr, &jobs, false).unwrap());
        assert!(drop_unwanted(&mgr, &jobs, true).unwrap());
        assert_eq!(count(&jobs), 1);
    }

    /// Laedt der Eintrag auf anderem Weg weiter, braucht niemand mehr seine Seite.
    #[tokio::test(flavor = "multi_thread")]
    async fn wer_wieder_laedt_oder_fertig_ist_braucht_den_browser_nicht_mehr() {
        let srv = spawn(config(5 * MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let page = "https://hoster.example/datei";
        let (mgr, items) = expired(&srv, dir.path(), &["a.bin"], |m, id| m.set_page(id, page).unwrap()).await;
        let id = items[0].id;
        let jobs = Browser::default();
        ask_browser(&mgr, &jobs).unwrap();
        assert_eq!(count(&jobs), 1);

        srv.set(Config { throttle_bps: Some(MB / 4), ..Config::new(8 * MB) });
        let opts = AddOptions { start: true, filename: Some("a.bin".into()), ..Default::default() };
        let (it, _) = mgr.add_or_reuse(&srv.url("/file?link=neu"), opts).await.unwrap();
        assert_eq!(it.id, id);
        until(|| mgr.get(id).unwrap().state == State::Running).await;
        assert!(ask_browser(&mgr, &jobs).unwrap());
        assert_eq!(count(&jobs), 0, "laedt schon");

        // Laeuft auch dieser Link ab, wird wieder gefragt
        mgr.pause_all().await.unwrap();
        srv.set(config(0));
        mgr.resume(id).await.unwrap();
        until(|| mgr.has_stale()).await;
        ask_browser(&mgr, &jobs).unwrap();
        assert_eq!(count(&jobs), 1);

        srv.set(Config::new(8 * MB));
        mgr.resume(id).await.unwrap();
        finished(&mgr, id).await;
        ask_browser(&mgr, &jobs).unwrap();
        assert_eq!(count(&jobs), 0, "schon fertig");
    }

    /// Ein Klick ohne Kennung kann eine ganz andere Datei derselben Seite meinen.
    #[tokio::test(flavor = "multi_thread")]
    async fn geratene_zuordnung_nimmt_keine_fremde_datei() {
        let srv = spawn(config(5 * MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let page = "https://hoster.example/datei";
        let (mgr, items) = expired(&srv, dir.path(), &["a.bin"], |m, id| m.set_page(id, page).unwrap()).await;
        let it = &items[0];
        let jobs = Browser::default();
        ask_browser(&mgr, &jobs).unwrap();
        let token = claim(&jobs);
        assert!(jobs.lock().unwrap().event(&token, "stuck", Instant::now()));
        let take = |token: Option<&str>, name| jobs.lock().unwrap().take(token, Some(page), Some(name), Instant::now()).unwrap();

        let other = spawn(Config::new(MB)).await;
        for token in [None, Some(token.as_str())] {
            let job = take(token, "b.zip");
            assert!(is_guess(&job, token));
            let url = other.url("/file");
            assert!(take_guess(&mgr, &jobs, job, &url, &[], Some("b.zip"), None).await.is_none());
            let now = mgr.get(it.id).unwrap();
            assert_eq!((now.state, now.done, &now.url), (State::Paused, it.done, &it.url));
            assert_eq!(jobs.lock().unwrap().entries(), [it.id], "der Auftrag wartet weiter");
        }

        srv.set(Config::new(8 * MB));
        let url = srv.url("/file?link=neu");
        let fremd = dir.path().join("fremd.bin");
        assert!(take_guess(&mgr, &jobs, take(None, "a.bin"), &url, &[], Some("a.bin"), Some(&fremd)).await.is_none());
        let got = take_guess(&mgr, &jobs, take(None, "a.bin"), &url, &[], Some("a.bin"), None).await.unwrap();
        assert_eq!((got.id, count(&jobs)), (it.id, 0));
        finished(&mgr, it.id).await;
        assert_eq!(sha256_file(Path::new(&it.path)), expected_sha256(8 * MB));

        // Velo hat sich selbst durchgeklickt: Das ist keine Vermutung
        let wish = Wish { go_on: true, ..Default::default() };
        jobs.lock().unwrap().add_wish(page, wish, Instant::now()).unwrap();
        let token = claim(&jobs);
        assert!(!is_guess(&take(Some(&token), "a.bin"), Some(&token)));
    }

    /// Der einzige Platz des Servers gehoert einem anderen Download von Velo.
    async fn occupy(srv: &TestServer, mgr: &Manager) -> i64 {
        srv.set(Config { max_conns: Some(1), throttle_bps: Some(MB / 4), ..Config::new(8 * MB) });
        let opts = AddOptions { start: true, filename: Some("lang.bin".into()), connections: Some(1), ..Default::default() };
        let id = mgr.add(&srv.url("/file?lang"), opts).await.unwrap().id;
        until(|| mgr.get(id).unwrap().state == State::Running && srv.stats.active.load(SeqCst) == 1).await;
        id
    }

    /// Bei vollem Server zaehlt nur der Name. War es doch eine andere Datei, behaelt jeder Eintrag
    /// seine eigene Seite, und der neue heisst, wie ihn der Browser nannte.
    #[tokio::test(flavor = "multi_thread")]
    async fn falsch_zugeordneter_klick_vertauscht_weder_seite_noch_namen() {
        let srv = spawn(config(5 * MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = ("https://forum.example/thema-1", "https://forum.example/thema-2");
        let (mgr, items) = expired(&srv, dir.path(), &["b.zip"], |m, id| m.set_click_page(id, one).unwrap()).await;
        let it = &items[0];
        let long = occupy(&srv, &mgr).await;
        let url = srv.url("/file?link=zwei");
        let got = go_on_with(&mgr, &url, &[], Some("b.zip"), Some(two), None).await.unwrap().unwrap();
        assert_eq!((got.id, got.state), (it.id, State::Queued));
        // Noch einmal geklickt, weil nichts passiert
        let opts = AddOptions { start: true, filename: Some("b.zip".into()), ..Default::default() };
        let (again, _) = mgr.add_or_reuse(&url, opts).await.unwrap();
        assert_eq!(again.id, it.id);
        remember_page(&mgr, again.id, None, Some(two)).unwrap();

        srv.set(Config::new(MB));
        mgr.pause(long).await.unwrap();
        let new = || mgr.list().unwrap().into_iter().find(|i| i.url == url && i.id != it.id);
        until(|| {
            mgr.tick(false);
            new().is_some_and(|i| i.state == State::Done)
        })
        .await;
        let new = new().unwrap();
        assert_eq!(new.filename, "b (1).zip");
        assert_eq!(mgr.get(it.id).unwrap().url, it.url);
        assert_eq!(mgr.click_page(it.id).unwrap().as_deref(), Some(one));
        assert_eq!(mgr.click_page(new.id).unwrap().as_deref(), Some(two));
    }

    /// Passt der Klick, gilt ab dann seine Seite.
    #[tokio::test(flavor = "multi_thread")]
    async fn passender_klick_bringt_seine_seite_mit() {
        let srv = spawn(config(5 * MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = ("https://forum.example/thema-1", "https://forum.example/thema-2");
        let (mgr, items) = expired(&srv, dir.path(), &["b.zip"], |m, id| m.set_click_page(id, one).unwrap()).await;
        let id = items[0].id;
        let long = occupy(&srv, &mgr).await;
        go_on_with(&mgr, &srv.url("/file?link=zwei"), &[], Some("b.zip"), Some(two), None).await.unwrap().unwrap();
        srv.set(Config::new(8 * MB));
        mgr.pause(long).await.unwrap();
        finished(&mgr, id).await;
        assert_eq!(mgr.click_page(id).unwrap().as_deref(), Some(two));
    }

    /// Der Auftrag bleibt, bis der Start die vermutete Datei geprueft hat.
    #[tokio::test(flavor = "multi_thread")]
    async fn vermutete_datei_bei_vollem_server_verbraucht_den_auftrag_nicht() {
        for fits in [false, true] {
            let srv = spawn(config(5 * MB)).await;
            let dir = tempfile::tempdir().unwrap();
            let page = "https://hoster.example/datei";
            let (mgr, items) = expired(&srv, dir.path(), &["a.bin"], |m, id| m.set_page(id, page).unwrap()).await;
            let id = items[0].id;
            let jobs = Browser::default();
            ask_browser(&mgr, &jobs).unwrap();
            let token = claim(&jobs);
            assert!(jobs.lock().unwrap().event(&token, "stuck", Instant::now()));
            let long = occupy(&srv, &mgr).await;

            let job = jobs.lock().unwrap().take(None, Some(page), Some("a.bin"), Instant::now()).unwrap();
            let url = srv.url("/file?link=neu");
            assert!(take_guess(&mgr, &jobs, job, &url, &[], Some("a.bin"), None).await.is_some());
            assert!(!jobs.lock().unwrap().waiting(), "es geht kein Tab auf");
            srv.set(Config::new(if fits { 8 * MB } else { MB }));
            mgr.pause(long).await.unwrap();
            if fits {
                finished(&mgr, id).await;
                ask_browser(&mgr, &jobs).unwrap();
                assert_eq!(count(&jobs), 0);
                continue;
            }
            until(|| mgr.get(id).unwrap().state == State::Paused).await;
            ask_browser(&mgr, &jobs).unwrap();
            assert_eq!(jobs.lock().unwrap().entries(), [id], "der Auftrag wartet weiter");
            assert!(mgr.get(id).unwrap().error.unwrap().contains("wartet auf einen frischen"));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn neu_laden_geht_einem_alten_vermerk_vor() {
        let srv = spawn(config(5 * MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let page = "https://hoster.example/datei";
        let (mgr, items) = expired(&srv, dir.path(), &["a.bin"], |m, id| m.set_page(id, page).unwrap()).await;
        assert!(mgr.has_stale());
        let jobs = Browser::default();
        to_browser(&mgr, &jobs, &vec![(items[0].clone(), page.into())]).await.unwrap();
        ask_browser(&mgr, &jobs).unwrap();
        let token = claim(&jobs);
        assert!(!jobs.lock().unwrap().finish(&token).unwrap().wish.go_on);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fortsetzen_haelt_die_uebrigen_nicht_auf() {
        let srv = spawn(config(5 * MB)).await;
        let dir = tempfile::tempdir().unwrap();
        let names = ["a.bin", "b.bin", "c.bin"];
        let page = |m: &Manager, id| m.set_click_page(id, &format!("https://forum{id}.example/")).unwrap();
        let (mgr, items) = expired(&srv, dir.path(), &names, page).await;
        srv.set(Config::new(8 * MB));
        let own = mgr.add(&srv.url("/file"), AddOptions { filename: Some("d.bin".into()), ..Default::default() }).await.unwrap();
        let mut ids: Vec<i64> = items.iter().map(|i| i.id).collect();
        ids.push(own.id);

        // Die Seite laesst sich nicht oeffnen, etwa ohne VPN
        let e = resume_with(&mgr, &ids, false, |_| Err("geht nicht".into())).await.unwrap_err();
        assert_eq!(e, "geht nicht");
        finished(&mgr, own.id).await;

        let opened = std::sync::Mutex::new(Vec::new());
        let open = |p: &str| {
            opened.lock().unwrap().push(p.to_string());
            Ok(())
        };
        let text = resume_with(&mgr, &ids, false, open).await.unwrap().unwrap();
        assert_eq!(opened.lock().unwrap().len(), MAX_PAGES);
        assert!(text.contains("weitere (1)"), "{text}");
        let text = resume_with(&mgr, &ids[..2], false, open).await.unwrap().unwrap();
        assert!(!text.contains("weitere"), "{text}");
        assert_eq!(resume_with(&mgr, &[own.id], true, open).await.unwrap(), None);
        assert!(items.iter().all(|i| mgr.get(i.id).unwrap().state == State::Paused));
    }

    #[test]
    fn nur_saubere_webseiten_werden_gemerkt() {
        let t = "0123456789abcdef0123456789abcdef";
        for (page, want) in [
            ("https://a.example/x?y=1#/datei/2".to_string(), Some("https://a.example/x?y=1#/datei/2")),
            ("https://nutzer:geheim@a.example/x".into(), Some("https://a.example/x")),
            (format!("https://a.example/x#velo-job={t}"), Some("https://a.example/x")),
            (format!("https://a.example/x#/ordner&velo-job={t}"), Some("https://a.example/x#/ordner")),
            ("file:///C:/x.html".into(), None),
            ("javascript:alert(1)".into(), None),
            ("about:blank".into(), None),
            ("".into(), None),
        ] {
            assert_eq!(clean_page(&page).as_deref(), want, "{page}");
        }
    }
}
