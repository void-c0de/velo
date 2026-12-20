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
}
