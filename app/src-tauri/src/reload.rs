//! „Neu laden“: alles von vorn. Kam ein Download ueber den Browser, holt der auch den frischen
//! Link, denn der alte ist meist abgelaufen. Bis dahin bleibt der bisherige Stand liegen.

use std::time::Instant;

use tauri::State;
use url::Url;
use velo_core::{Item, Manager};

use crate::browser_jobs::{Job, Wish};
use crate::waiting::{blocking, net_guard};
use crate::{AppState, Browser, Res, err, pump_browser};

/// Wie viele davon erst der Browser holen muss.
#[tauri::command]
pub async fn reload_items(app: tauri::AppHandle, s: State<'_, AppState>, ids: Vec<i64>) -> Res<usize> {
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
    use velo_testserver::{Page, spawn_pages};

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
