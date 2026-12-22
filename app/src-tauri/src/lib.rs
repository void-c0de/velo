//! Tauri-Schicht: duenne Befehle ueber `velo_core::Manager`.
//! Live-Status geht ueber einen Tauri-Channel (nicht Events), ~30x pro Sekunde.

mod activity;
mod archive;
mod archive_cleanup;
mod archive_jobs;
mod archive_parts;
mod archive_passwords;
mod archive_queue;
mod awake;
mod browser_jobs;
mod browser_queue;
mod checksum;
mod clicknload;
mod extension;
mod folders;
mod keep;
mod hoster_accounts;
mod leftovers;
mod moves;
mod logbook;
mod notify;
mod rar5;
mod reload;
mod trouble;
mod updater;
mod waiting;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::ipc::Channel;
use tauri::{Emitter as _, Manager as _, State};
use tauri_plugin_opener::OpenerExt;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::{Effect, EffectsBuilder};
use velo_core::{AddOptions, Item, LinkCheck, Manager, NetStatus, Settings, Tick};
use velo_bridge::{Reply, Request};
use velo_engine::net::NetInterface;

use archive_queue::Queue;
use browser_jobs::{Existing, Wish};
use folders::wanted_dir;
use waiting::{adapters, blocking, net_guard};

struct AppState {
    mgr: Manager,
    /// Aktueller Empfaenger der Live-Updates (wird beim Neuladen der Seite ersetzt).
    sink: Arc<Mutex<Option<Channel<Vec<Tick>>>>>,
    /// Vom Browser geschickte Link-Sammlungen, bis die Oberflaeche sie abholt.
    pending: Arc<Mutex<Vec<Grabbed>>>,
    clicknload_pending: Arc<Mutex<Vec<Grabbed>>>,
    /// Links, die ueber den Browser geholt werden
    browser: Browser,
}

type Browser = Arc<Mutex<browser_jobs::Jobs>>;

type Res<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
async fn list(s: State<'_, AppState>) -> Res<Vec<Item>> {
    let m = s.mgr.clone();
    blocking(move || m.list().map_err(err)).await?
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadTiming {
    retry_at: Option<i64>,
    scheduled_at: Option<i64>,
}

/// `None`: Der Download startet nur im Browser, Velo oeffnet die Seite dort.
/// `browser`: das steht schon fest (Ergebnis der Pruefung).
/// `existing`: gilt, wenn am Ziel schon eine Datei liegt. Ohne Angabe laedt Velo nichts doppelt.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn add_url(
    app: tauri::AppHandle,
    s: State<'_, AppState>,
    url: String,
    start: Option<bool>,
    filename: Option<String>,
    folder: Option<String>,
    dir: Option<String>,
    headers: Option<Vec<(String, String)>>,
    timing: Option<DownloadTiming>,
    browser: Option<bool>,
    existing: Option<Existing>,
) -> Res<Option<velo_core::Added>> {
    let url = url.trim().to_string();
    let wish = Wish { filename: filename.clone(), folder: folder.clone(), dir: dir.clone(), existing, ..Default::default() };
    let m = s.mgr.clone();
    let dir = blocking(move || wanted_dir(&m, folder, dir, None)).await??;
    if browser == Some(true) {
        queue_browser(&app, &s.mgr, &s.browser, &url, wish).await?;
        return Ok(None);
    }
    let opts = AddOptions {
        start: start.unwrap_or(true),
        retry_at: timing.as_ref().and_then(|t| t.retry_at),
        scheduled_at: timing.and_then(|t| t.scheduled_at),
        filename,
        dir,
        headers: headers.unwrap_or_default(),
        ..Default::default()
    };
    match add_as(&s.mgr, &url, opts, existing).await {
        Ok((it, how)) => {
            ask_again(&app, &it, how);
            Ok(Some(how))
        }
        Err(velo_core::Error::Browser { .. }) => {
            queue_browser(&app, &s.mgr, &s.browser, &url, wish).await?;
            Ok(None)
        }
        Err(e) => Err(err(e)),
    }
}

/// Legt einen Download an und haelt sich an die Wahl fuer eine vorhandene Datei.
async fn add_as(
    mgr: &Manager,
    url: &str,
    opts: AddOptions,
    existing: Option<Existing>,
) -> velo_core::Result<(Item, velo_core::Added)> {
    match existing {
        // Immer ein eigener Eintrag, der Kern sucht einen freien Namen
        Some(Existing::Rename) => mgr.add(url, opts).await.map(|it| (it, velo_core::Added::New)),
        _ => mgr.add_or_reuse(url, AddOptions { replace: opts.replace || existing.is_some(), ..opts }).await,
    }
}

/// Die Datei liegt schon fertig da: Die Oberflaeche zeigt, wo, und fragt nach.
fn ask_again(app: &tauri::AppHandle, it: &Item, how: velo_core::Added) -> bool {
    let ask = how == velo_core::Added::Already && it.state == velo_core::State::Done;
    if ask {
        let _ = app.emit("velo://already", serde_json::json!({ "id": it.id, "filename": it.filename, "path": it.path }));
    }
    ask
}

async fn queue_browser(
    app: &tauri::AppHandle,
    mgr: &Manager,
    jobs: &Browser,
    url: &str,
    wish: Wish,
) -> Res<()> {
    net_guard(mgr).await?;
    jobs.lock().unwrap().add_wish(url, wish, Instant::now())?;
    pump_browser(app, mgr, jobs).await;
    Ok(())
}

/// Oeffnet wartende Seiten, solange Plaetze frei sind, und meldet den Stand.
/// Der Browser laesst sich nicht an das VPN binden: fehlt es, wird nichts geoeffnet.
async fn pump_browser(app: &tauri::AppHandle, mgr: &Manager, jobs: &Browser) {
    while jobs.lock().unwrap().waiting() {
        let slots = browser_queue::slots(mgr, jobs).await;
        let online = net_guard(mgr).await.is_ok();
        let next = jobs.lock().unwrap().next_page(Instant::now(), online, slots);
        let Some(url) = next else { break };
        if let Err(e) = app.opener().open_url(url, None::<&str>) {
            logbook::error("Browser", format!("Seite laesst sich nicht oeffnen: {e}"));
        }
    }
    save_browser(mgr, jobs).await;
    let views = jobs.lock().unwrap().views();
    let _ = app.emit("velo://browser-jobs", views);
}

const BROWSER_KEY: &str = "browser-auftraege";

/// Sichert offene Auftraege fuer den naechsten Start, wenn sich etwas geaendert hat.
async fn save_browser(mgr: &Manager, jobs: &Browser) {
    // Aussen `None`: Was in der Datenbank steht, ist noch unbekannt
    static SAVED: Mutex<Option<Option<String>>> = Mutex::new(None);
    let (m, jobs) = (mgr.clone(), jobs.clone());
    let work = move || {
        // Erst sperren, dann den Stand holen: So gewinnt immer der neueste
        let mut saved = SAVED.lock().unwrap();
        let now = jobs.lock().unwrap().save();
        if saved.as_ref() != Some(&now) {
            if let Err(e) = m.set_note(BROWSER_KEY, now.as_deref()) {
                logbook::error("Browser", format!("Auftraege nicht gesichert: {e}"));
                return;
            }
            *saved = Some(now);
        }
    };
    let _ = blocking(work).await;
}

#[tauri::command]
fn browser_jobs(s: State<'_, AppState>) -> Vec<browser_jobs::JobView> {
    s.browser.lock().unwrap().views()
}

/// Ohne `id`: alle Auftraege aus der letzten Sitzung fortsetzen.
#[tauri::command]
async fn retry_browser_job(app: tauri::AppHandle, s: State<'_, AppState>, id: Option<String>) -> Res<()> {
    net_guard(&s.mgr).await?;
    {
        let mut jobs = s.browser.lock().unwrap();
        match id {
            Some(id) => jobs.retry_now(&id, Instant::now())?,
            None => jobs.resume_all(),
        }
    }
    pump_browser(&app, &s.mgr, &s.browser).await;
    Ok(())
}

/// Ohne `id`: alle Auftraege verwerfen.
#[tauri::command]
async fn cancel_browser_job(app: tauri::AppHandle, s: State<'_, AppState>, id: Option<String>) -> Res<()> {
    {
        let mut jobs = s.browser.lock().unwrap();
        match id {
            Some(id) => jobs.remove(&id),
            None => jobs.clear(),
        }
    }
    pump_browser(&app, &s.mgr, &s.browser).await;
    Ok(())
}

#[derive(Clone, serde::Serialize)]
struct Grabbed {
    links: Vec<velo_links::Link>,
    packages: Vec<velo_links::Package>,
    /// Cookie/Referer der Quellseite, gehen beim Laden mit.
    headers: Vec<(String, String)>,
}

/// Findet alle Links in markiertem Text/HTML (ohne Netzwerk).
#[tauri::command(async)]
fn grab_links(text: String, html: Option<String>, base: Option<String>) -> Grabbed {
    grab(&text, html.as_deref(), base.as_deref(), Vec::new())
}

fn grab(text: &str, html: Option<&str>, base: Option<&str>, headers: Vec<(String, String)>) -> Grabbed {
    let mut links = match html.filter(|h| !h.trim().is_empty()) {
        Some(h) => velo_links::grab_html(h, base),
        None => Vec::new(),
    };
    // Klartext ergaenzt, was im HTML fehlt (z. B. reiner Text in der Zwischenablage)
    for l in velo_links::grab(text) {
        if !links.iter().any(|x| x.url == l.url) {
            links.push(l);
        }
    }
    let packages = velo_links::packages(&links);
    Grabbed { links, packages, headers }
}

/// Holt die vom Browser geschickten Sammlungen ab (leert die Warteschlange).
#[tauri::command]
fn take_pending(s: State<'_, AppState>) -> Vec<Grabbed> {
    std::mem::take(&mut *s.pending.lock().unwrap())
}

/// Vom Nutzer zu bestaetigende Link-Pakete aus Click’n’Load.
#[tauri::command]
fn take_clicknload(s: State<'_, AppState>) -> Vec<Grabbed> {
    std::mem::take(&mut *s.clicknload_pending.lock().unwrap())
}

/// VPN fehlt: Auftrag zurueck in die Schlange. Die Seite geht neu auf, sobald es wieder da ist.
async fn requeue(app: &tauri::AppHandle, mgr: &Manager, jobs: &Browser, token: &str) {
    let _ = jobs.lock().unwrap().retry(token, Instant::now());
    pump_browser(app, mgr, jobs).await;
}

/// Beantwortet Anfragen der Browser-Erweiterung (ueber den Native Host).
async fn on_bridge(app: tauri::AppHandle, mgr: Manager, pending: Arc<Mutex<Vec<Grabbed>>>, browser: Browser, req: Request) -> Reply {
    let deadline = tokio::time::Instant::now() + waiting::REPLY_LIMIT;
    match req {
        Request::Ping => Reply::ok(),
        Request::Grab { text, html, page, headers } => {
            let g = grab(&text, html.as_deref(), page.as_deref(), headers);
            if g.links.is_empty() {
                return Reply::err("Keine Links gefunden");
            }
            let n = g.links.len();
            pending.lock().unwrap().push(g);
            let _ = app.emit("velo://grab", ());
            show_main(&app);
            Reply { info: Some(if n == 1 { "1 Link".into() } else { format!("{n} Links") }), ..Reply::ok() }
        }
        Request::Job { token, event } => {
            // Ohne VPN nicht weiterklicken lassen. Die Erweiterung schliesst dann den Tab.
            if event != "closed"
                && let Err(e) = net_guard(&mgr).await
            {
                requeue(&app, &mgr, &browser, &token).await;
                return Reply::blocked(e);
            }
            let ok = browser.lock().unwrap().event(&token, &event, Instant::now());
            if event != "clicked" {
                pump_browser(&app, &mgr, &browser).await;
            }
            if ok { Reply::ok() } else { Reply::err("Unbekannter Auftrag") }
        }
        Request::Keep { path, since } => {
            let path = PathBuf::from(path);
            let p = path.clone();
            let m = mgr.clone();
            let kept = tauri::async_runtime::spawn_blocking(move || {
                // Erst merken: Nach einem Absturz legt der naechste Start die Datei zurueck
                m.remember_aside(&p).is_ok() && keep::put_aside(&p, since)
            });
            let kept = kept.await.unwrap_or(false);
            if !kept {
                return Reply::err("Dort liegt keine Datei.");
            }
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(keep::LIMIT).await;
                let _ = tauri::async_runtime::spawn_blocking(move || keep::put_back(&path)).await;
            });
            Reply::ok()
        }
        Request::Download { url, filename, headers, job, dir, target, page } => {
            let target = target.map(PathBuf::from).filter(|t| t.is_absolute());
            if let Some(t) = target.clone() {
                let _ = tauri::async_runtime::spawn_blocking(move || keep::put_back(&t)).await;
            }
            if let Err(e) = net_guard(&mgr).await {
                if let Some(token) = &job {
                    requeue(&app, &mgr, &browser, token).await;
                }
                return Reply::blocked(e);
            }
            let received = {
                let referer = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("referer")).map(|(_, v)| v.as_str());
                browser_queue::receive(&browser, job.as_deref(), referer, filename.as_deref())
            };
            let (mut found, place) = received.unzip();
            let guess = found.take_if(|j| reload::is_guess(j, job.as_deref()));
            let wish = found.as_ref().map(|j| j.wish.clone()).unwrap_or_default();
            let (folder, filename) = (wish.folder, wish.filename.or(filename));
            // „Ersetzen“ im LinkGrabber meint die Datei in Velos Ordner, nicht die im Ordner des Browsers
            let dir = dir.filter(|_| wish.existing != Some(Existing::Replace) && wish.dir.is_none());
            let target = target.filter(|_| wish.dir.is_none());
            let (notice, name) = (app.clone(), filename.clone().unwrap_or_else(|| url.clone()));
            let shown = name.clone();
            let work = async move {
                // Belegt den Platz, bis der Download in der Liste steht
                let place = place;
                if let Some(job) = guess {
                    let got = reload::take_guess(&mgr, &browser, job, &url, &headers, filename.as_deref(), target.as_deref()).await;
                    if let Some(it) = got {
                        browser_queue::put_first(&mgr, &browser, (it.id, it.created_at)).await;
                        drop(place);
                        pump_browser(&app, &mgr, &browser).await;
                        let _ = app.emit("velo://added", (&it.filename, velo_core::Added::Resumed));
                        return Reply { info: Some(it.filename), ..Reply::ok() };
                    }
                }
                pump_browser(&app, &mgr, &browser).await;
                let m = mgr.clone();
                let wanted = dir.clone();
                let (job, chosen) = (found.clone(), wish.dir);
                let (entry, dir, missing) = match blocking(move || {
                    let entry = job.and_then(|j| reload::waiting_entry(&m, &j));
                    let missing = wanted.filter(|d| entry.is_none() && !std::path::Path::new(d).is_dir());
                    wanted_dir(&m, folder, chosen, dir).map(|dir| (entry, dir, missing))
                })
                .await
                .flatten()
                {
                    Ok(found) => found,
                    Err(e) => return Reply::err(e),
                };
                if entry.is_none() && wish.go_on {
                    let e = "Der Eintrag ist nicht mehr in der Liste.";
                    let text = format!("Nicht geladen: „{name}“. {e}", name = shown);
                    let _ = app.emit("velo://notice", serde_json::json!({ "kind": "info", "text": text }));
                    return Reply::ok();
                }
                // Vom Nutzer angeklickt: Vielleicht wartet ein abgelaufener Download genau darauf
                if found.is_none() {
                    match reload::go_on_with(&mgr, &url, &headers, filename.as_deref(), page.as_deref(), target.as_deref()).await {
                        Ok(Some(it)) => {
                            let _ = reload::remember_page(&mgr, it.id, None, page.as_deref());
                            // Auch dieser Link laeuft wieder ab
                            browser_queue::put_first(&mgr, &browser, (it.id, it.created_at)).await;
                            let _ = app.emit("velo://added", (&it.filename, velo_core::Added::Resumed));
                            return Reply { info: Some(it.filename), ..Reply::ok() };
                        }
                        Ok(None) => {}
                        // Der normale Weg fragt noch einmal und meldet, was nicht geht
                        Err(e) => logbook::info("Browser", format!("Kein frischer Link: {e}")),
                    }
                }
                let mut opts = AddOptions { start: true, filename, dir, headers, ..Default::default() };
                // „Ersetzen“ im Browser: genau diese Datei
                if let Some((dir, name)) = target.as_deref().and_then(|t| Some((t.parent()?, t.file_name()?.to_str()?))) {
                    opts.dir = Some(dir.into());
                    opts.filename = Some(name.into());
                    opts.replace = true;
                    opts.exact_name = true;
                } else if let Some(d) = missing {
                    let text = format!("Der Ordner „{d}“ ist nicht erreichbar. Velo speichert im eigenen Download-Ordner.");
                    let _ = app.emit("velo://notice", serde_json::json!({ "kind": "error", "text": text }));
                }
                let added = match entry {
                    // Der alte Link war abgelaufen: an derselben Stelle weiter
                    Some(id) if wish.go_on => match mgr.refresh_from(id, &url, &opts.headers).await {
                        // Inzwischen von Hand angehalten: Der frische Link ist nur gemerkt
                        Ok(it) if it.state == velo_core::State::Paused => return Reply { info: Some(it.filename), ..Reply::ok() },
                        Ok(it) => Ok((it, velo_core::Added::Resumed)),
                        // Der Eintrag sagt, warum er anhaelt. Der Browser soll die fremde Datei auch nicht laden.
                        Err(e) if e.is_other_file() => {
                            let text = format!("Nicht geladen: „{name}“. {e}", name = shown);
                            let _ = app.emit("velo://notice", serde_json::json!({ "kind": "error", "text": text }));
                            return Reply::ok();
                        }
                        Err(e) => Err(e),
                    },
                    // „Neu laden“: Der Eintrag hat auf diesen Link gewartet
                    Some(id) => mgr.redownload_from(id, &url, &opts.headers).await.map(|it| (it, velo_core::Added::New)),
                    None => add_as(&mgr, &url, opts, wish.existing).await,
                };
                match added {
                    Ok((it, how)) => {
                        let _ = reload::remember_page(&mgr, it.id, found.as_ref(), page.as_deref());
                        if found.is_some() {
                            browser_queue::put_first(&mgr, &browser, (it.id, it.created_at)).await;
                        }
                        let _ = app.emit("velo://added", (&it.filename, how));
                        if ask_again(&app, &it, how) {
                            show_main(&app);
                        }
                        Reply { info: Some(it.filename), ..Reply::ok() }
                    }
                    // VPN waehrend der Abfrage weggefallen?
                    Err(e @ velo_core::Error::Network(_)) => Reply::blocked(e.to_string()),
                    Err(e) if net_guard(&mgr).await.is_err() => Reply::blocked(e.to_string()),
                    Err(e) => Reply::err(e.to_string()),
                }
            };
            waiting::reply_by(deadline, work, move |e| {
                let text = format!("Nicht geladen: „{name}“. {e}");
                let _ = notice.emit("velo://notice", serde_json::json!({ "kind": "error", "text": text }));
            })
            .await
        }
    }
}

#[tauri::command]
async fn check_link(s: State<'_, AppState>, url: String) -> Res<LinkCheck> {
    Ok(s.mgr.check_link(&url).await)
}

#[tauri::command]
async fn schedule_download(s: State<'_, AppState>, id: i64, scheduled_at: Option<i64>) -> Res<()> {
    s.mgr.schedule(id, scheduled_at).await.map_err(err)
}

#[tauri::command]
async fn schedule_download_pause(s: State<'_, AppState>, id: i64, pause_at: Option<i64>) -> Res<()> {
    s.mgr.schedule_pause(id, pause_at).await.map_err(err)
}

#[tauri::command]
async fn pause(app: tauri::AppHandle, s: State<'_, AppState>, id: i64) -> Res<()> {
    s.mgr.pause(id).await.map_err(err)?;
    drop_unwanted(&app, &s, true).await
}

#[tauri::command]
async fn resume(app: tauri::AppHandle, s: State<'_, AppState>, id: i64) -> Res<()> {
    reload::resume(&app, &s.mgr, &[id], true).await
}

#[tauri::command]
async fn remove(app: tauri::AppHandle, s: State<'_, AppState>, archives: State<'_, Queue>, id: i64, delete_file: bool) -> Res<()> {
    if delete_file {
        archives.not_reading(id)?;
    }
    s.mgr.remove(id, delete_file).await.map_err(err)?;
    drop_unwanted(&app, &s, false).await
}

#[tauri::command]
async fn clear_list(app: tauri::AppHandle, s: State<'_, AppState>, all: bool, delete_partial: bool) -> Res<usize> {
    let n = s.mgr.clear(all, delete_partial).await.map_err(err)?;
    drop_unwanted(&app, &s, false).await?;
    Ok(n)
}

#[tauri::command]
async fn remove_items(
    app: tauri::AppHandle,
    s: State<'_, AppState>,
    archives: State<'_, Queue>,
    ids: Vec<i64>,
    files: velo_core::FileMode,
) -> Res<velo_core::Removed> {
    let removed = archives.remove_items(&s.mgr, &ids, files).await?;
    drop_unwanted(&app, &s, false).await?;
    Ok(removed)
}

/// Fuer Entferntes und (`paused`) Angehaltenes geht kein Tab mehr auf. Die Handlung selbst hat da
/// schon geklappt, ein Fehler gehoert deshalb nur ins Protokoll.
async fn drop_unwanted(app: &tauri::AppHandle, s: &AppState, paused: bool) -> Res<()> {
    let (m, b) = (s.mgr.clone(), s.browser.clone());
    match blocking(move || reload::drop_unwanted(&m, &b, paused)).await.flatten() {
        Ok(true) => pump_browser(app, &s.mgr, &s.browser).await,
        Ok(false) => {}
        Err(e) => logbook::error("Browser", e),
    }
    Ok(())
}

#[tauri::command]
async fn redownload_items(s: State<'_, AppState>, archives: State<'_, Queue>, ids: Vec<i64>) -> Res<()> {
    archives.none_reading(&ids)?;
    s.mgr.redownload_items(&ids).await.map_err(err)
}

#[tauri::command]
async fn pause_items(app: tauri::AppHandle, s: State<'_, AppState>, ids: Vec<i64>) -> Res<()> {
    s.mgr.pause_items(&ids).await.map_err(err)?;
    drop_unwanted(&app, &s, true).await
}

#[tauri::command]
async fn resume_items(app: tauri::AppHandle, s: State<'_, AppState>, ids: Vec<i64>) -> Res<()> {
    reload::resume(&app, &s.mgr, &ids, false).await
}

#[tauri::command]
async fn reorder(s: State<'_, AppState>, ids: Vec<i64>, before: Option<i64>) -> Res<()> {
    s.mgr.reorder(&ids, before).map_err(err)
}

#[tauri::command]
async fn pause_all(app: tauri::AppHandle, s: State<'_, AppState>) -> Res<()> {
    s.mgr.pause_all().await.map_err(err)?;
    drop_unwanted(&app, &s, true).await
}

#[tauri::command]
async fn resume_all(app: tauri::AppHandle, s: State<'_, AppState>) -> Res<()> {
    let m = s.mgr.clone();
    let items = blocking(move || m.list().map_err(err)).await??;
    let ids: Vec<i64> = items.iter().map(|i| i.id).collect();
    reload::resume(&app, &s.mgr, &ids, false).await
}

/// Ordnerauswahl von Windows. `None`: abgebrochen.
#[tauri::command]
async fn choose_folder(app: tauri::AppHandle, current: Option<String>, title: Option<String>) -> Res<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let title = title.unwrap_or_else(|| local("Speicherort für Downloads", "Download folder").into());
    let mut d = app.dialog().file().set_title(title);
    if let Some(dir) = current.filter(|d| std::path::Path::new(d).is_dir()) {
        d = d.set_directory(dir);
    }
    let picked = tauri::async_runtime::spawn_blocking(move || d.blocking_pick_folder()).await.map_err(err)?;
    picked.map(|p| p.into_path().map(|p| p.to_string_lossy().into_owned()).map_err(err)).transpose()
}

#[tauri::command]
async fn open_file(app: tauri::AppHandle, s: State<'_, AppState>, id: i64) -> Res<()> {
    let m = s.mgr.clone();
    blocking(move || {
        if m.is_moving(id) {
            return Err("Die Datei wird gerade verschoben.".into());
        }
        let path = std::path::PathBuf::from(m.get(id).map_err(err)?.path);
        folders::existing_file(&path)?;
        app.opener().open_path(path.to_string_lossy(), None::<&str>).map_err(err)
    })
    .await?
}

/// Markiert die Datei im Explorer. Fehlt sie, geht der naechste vorhandene Ordner auf.
#[tauri::command]
async fn show_in_folder(app: tauri::AppHandle, s: State<'_, AppState>, id: i64) -> Res<()> {
    let m = s.mgr.clone();
    blocking(move || {
        let path = std::path::PathBuf::from(m.get(id).map_err(err)?.path);
        if path.exists() {
            return app.opener().reveal_item_in_dir(path).map_err(err);
        }
        let dir = folders::nearest_dir(&path)?;
        app.opener().open_path(dir.to_string_lossy(), None::<&str>).map_err(err)
    })
    .await?
}

/// Oeffnet einen vorhandenen Ordner, ohne Angabe den Download-Ordner. Nie Dateien.
#[tauri::command]
async fn open_folder(app: tauri::AppHandle, s: State<'_, AppState>, dir: Option<String>) -> Res<()> {
    let dir = dir.map_or_else(|| s.mgr.settings().download_dir, Into::into);
    blocking(move || {
        let dir = folders::existing_dir(&dir)?;
        app.opener().open_path(dir.to_string_lossy(), None::<&str>).map_err(err)
    })
    .await?
}

#[tauri::command]
async fn get_settings(s: State<'_, AppState>) -> Res<Settings> {
    let m = s.mgr.clone();
    blocking(move || m.settings()).await
}

#[tauri::command]
async fn set_settings(app: tauri::AppHandle, s: State<'_, AppState>, settings: Settings) -> Res<NetStatus> {
    // Der Reihe nach, sonst gewinnt bei schnellem Umstellen ein aelterer Stand
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = TURN.lock().await;
    let data = app.path().app_data_dir().map_err(err)?;
    folders::save_settings(&s.mgr, &data, settings, |s| {
        apply_effect(&app, &s.window_effect);
        apply_autostart(s.autostart);
    })
    .await
}

#[tauri::command]
async fn list_interfaces() -> Res<Vec<NetInterface>> {
    adapters(velo_engine::net::interfaces).await
}

#[tauri::command]
async fn net_status(s: State<'_, AppState>) -> Res<NetStatus> {
    let m = s.mgr.clone();
    let status = blocking(move || m.net_status()).await?;
    logbook::vpn(&status);
    Ok(status)
}

/// Mica / Mica Alt / Acrylic zur Laufzeit umschalten.
fn apply_effect(app: &tauri::AppHandle, name: &str) {
    let effect = match name {
        "mica-alt" => Effect::Tabbed,
        "acrylic" => Effect::Acrylic,
        _ => Effect::Mica,
    };
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_effects(EffectsBuilder::new().effect(effect).build());
    }
}

/// Fenster wieder zeigen (Tray-Klick).
fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Sprache der Oberflaeche. Sie entscheidet selbst (Einstellung oder Windows) und meldet es hier.
static ENGLISH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Text ausserhalb der Oberflaeche (Tray, Ordnerauswahl, Antworten an die Erweiterung)
fn local<'a>(de: &'a str, en: &'a str) -> &'a str {
    if ENGLISH.load(std::sync::atomic::Ordering::Relaxed) { en } else { de }
}

fn tray_menu(app: &tauri::AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let open = MenuItem::with_id(app, "open", local("Velo öffnen", "Open Velo"), true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", local("Beenden", "Quit"), true, None::<&str>)?;
    Menu::with_items(app, &[&open, &quit])
}

#[tauri::command]
fn set_language(app: tauri::AppHandle, lang: String) -> Result<(), String> {
    ENGLISH.store(lang == "en", std::sync::atomic::Ordering::Relaxed);
    trouble::tell(&app);
    let Some(tray) = app.tray_by_id("main") else { return Ok(()) };
    let menu = tray_menu(&app).map_err(|e| e.to_string())?;
    tray.set_menu(Some(menu)).map_err(|e| e.to_string())
}

/// Laenger dauert „Beenden“ nie.
const QUIT_LIMIT: Duration = Duration::from_secs(3);

/// Tray-Symbol: Linksklick oeffnet, Menue mit Oeffnen/Beenden, Tooltip zeigt die Geschwindigkeit.
fn build_tray(app: &tauri::App, mgr: Manager) -> tauri::Result<()> {
    let menu = tray_menu(app.handle())?;
    let mut b = TrayIconBuilder::with_id("main")
        .tooltip("Velo")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, e| match e.id.as_ref() {
            "open" => show_main(app),
            "quit" => {
                // Stand sichern, dann beenden. Beenden muss immer gehen.
                let (m, app, archives) = (mgr.clone(), app.clone(), app.state::<Queue>().inner().clone());
                // Ab hier faengt kein Archiv mehr an
                std::mem::forget(archives.hold());
                waiting::quit(
                    QUIT_LIMIT,
                    // 7-Zip liefe sonst allein weiter
                    async move { tokio::join!(m.checkpoint_all(), archives.halt(&m, QUIT_LIMIT)); },
                    move || app.exit(0),
                    || {
                        logbook::error("Ende", "Sichern dauerte zu lange");
                        logbook::finish();
                        std::process::exit(0)
                    },
                );
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.build(app)?;
    Ok(())
}

fn fmt_speed(bps: f64) -> String {
    if bps >= 1024.0 * 1024.0 {
        format!("{:.1} MB/s", bps / 1048576.0).replace('.', local(",", "."))
    } else {
        format!("{:.0} KB/s", bps / 1024.0)
    }
}

/// Die Oberflaeche meldet sich fuer Live-Updates an.
#[tauri::command]
fn subscribe(s: State<AppState>, on_tick: Channel<Vec<Tick>>) {
    *s.sink.lock().unwrap() = Some(on_tick);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// Autostart nur fuer die installierte App (der Dev-Build soll nicht mit Windows starten).
fn apply_autostart(on: bool) {
    #[cfg(all(windows, not(debug_assertions)))]
    if let Ok(exe) = std::env::current_exe()
        && let Err(e) = velo_bridge::register::set_autostart(on, &exe)
    {
        logbook::error("Autostart", e.to_string());
    }
    #[cfg(any(not(windows), debug_assertions))]
    let _ = on;
}

/// Meldet den mitgelieferten Native Host bei den Browsern an (bei jedem Start,
/// damit ein verschobenes Velo weiter funktioniert).
#[cfg(windows)]
fn register_browser_host(data: &std::path::Path) {
    let Some(host) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("velo-host.exe"))) else {
        return;
    };
    if !host.exists() {
        return;
    }
    if let Err(e) = velo_bridge::register::install(&host, &data.join("native"), &velo_bridge::register::browsers()) {
        logbook::error("Browser", format!("Anmeldung fehlgeschlagen: {e}"));
    }
}

pub fn run() {
    // Vom Deinstaller aufgerufen: Spuren in der Registry entfernen, ohne Fenster
    if std::env::args().any(|a| a == "--unregister") {
        #[cfg(windows)]
        {
            let _ = velo_bridge::register::uninstall(&velo_bridge::register::browsers());
            if let Ok(exe) = std::env::current_exe() {
                let _ = velo_bridge::register::set_autostart(false, &exe);
            }
        }
        return;
    }
    let minimized = std::env::args().any(|a| a == "--minimized");
    tauri::Builder::default()
        // muss als erstes Plugin stehen: ein zweiter Start holt nur das vorhandene Fenster nach vorn
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updater::UpdateState::default())
        .manage(hoster_accounts::AccountChanges::default())
        .manage(Queue::default())
        .manage(trouble::Pending::default())
        .setup(move |app| {
            let data = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data)?;
            logbook::start(&data);
            let downloads = app
                .path()
                .download_dir()
                .unwrap_or_else(|_| data.join("Downloads"));
            // Der Merkzettel kennt die gewaehlte Schnittstelle auch dann, wenn die Datenbank kaputt ist
            let interface = velo_bridge::vpn::chosen(&data);
            let defaults = Settings { interface, ..Settings::new(downloads) };
            let (mgr, trouble) = Manager::open_or_rescue(&data.join(velo_bridge::vpn::DB), defaults)?;
            // Vor allem anderen: Stuerzt der Start ab, muss der Native Host Bescheid wissen
            if let Err(e) = folders::note_vpn(&data, mgr.settings().interface.as_deref()) {
                logbook::error("VPN", e);
            }
            let aside = mgr.take_aside();
            if !aside.is_empty() {
                tauri::async_runtime::spawn_blocking(move || aside.iter().for_each(|p| keep::put_back(p)));
            }
            let archives = app.state::<Queue>().inner().clone();
            archives.load(&mgr);
            archives.start(app.handle().clone(), mgr.clone(), leftovers::clean_up(&mgr));
            if let Err(e) = hoster_accounts::load(&mgr) {
                logbook::error("Konten", e.to_string());
            }
            apply_effect(app.handle(), &mgr.settings().window_effect);
            apply_autostart(mgr.settings().autostart);
            #[cfg(windows)]
            register_browser_host(&data);
            // Fenster ist anfangs unsichtbar (kein Aufblitzen); beim Autostart bleibt es im Tray
            if !minimized {
                show_main(app.handle());
            }
            let sink: Arc<Mutex<Option<Channel<Vec<Tick>>>>> = Default::default();
            build_tray(app, mgr.clone())?;
            *app.state::<trouble::Pending>().0.lock().unwrap() = trouble;

            let (m, sk, handle) = (mgr.clone(), sink.clone(), app.handle().clone());
            let n = std::sync::atomic::AtomicU32::new(0);
            tauri::async_runtime::spawn(async move {
                // pausierte Downloads aus der letzten Sitzung bleiben pausiert; wartende startet die Schleife
                let _loop = m.spawn_loop(move |ticks| {
                    // Tooltip ca. 1x pro Sekunde
                    if n.fetch_add(1, std::sync::atomic::Ordering::Relaxed).is_multiple_of(30) {
                        let speed: f64 = ticks.iter().map(|t| t.speed).sum();
                        let active = ticks.iter().filter(|t| t.state == velo_store::State::Running).count();
                        let tip = if active > 0 {
                            format!("Velo · {active} {} · {}", local("aktiv", "active"), fmt_speed(speed))
                        } else {
                            "Velo".to_string()
                        };
                        if let Some(t) = handle.tray_by_id("main") {
                            let _ = t.set_tooltip(Some(tip));
                        }
                    }
                    if let Some(ch) = sk.lock().unwrap().as_ref() {
                        let _ = ch.send(ticks);
                    }
                });
            });
            let pending: Arc<Mutex<Vec<Grabbed>>> = Default::default();
            let browser: Browser = Default::default();
            if let Ok(Some(saved)) = mgr.note(BROWSER_KEY) {
                browser.lock().unwrap().restore(&saved, Instant::now());
            }
            browser_queue::restore(&mgr, &browser);
            activity::watch(app.handle().clone(), mgr.clone(), browser.clone(), archives);
            moves::watch(app.handle().clone(), mgr.clone());
            let (h, m, b) = (app.handle().clone(), mgr.clone(), browser.clone());
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let (m2, b2) = (m.clone(), b.clone());
                    let stale = blocking(move || reload::ask_browser(&m2, &b2)).await.flatten().unwrap_or_else(|e| {
                        logbook::error("Browser", e);
                        false
                    });
                    let (changed, waiting) = {
                        let mut jobs = b.lock().unwrap();
                        (jobs.expire(Instant::now()), jobs.waiting())
                    };
                    // Auch wartende: So geht es von selbst weiter, egal wodurch ein Download-Platz
                    // frei wird (fertig, Fehler, Pause, entfernt, Einstellung) oder das VPN zurueckkommt
                    if stale || changed || waiting {
                        pump_browser(&h, &m, &b).await;
                    }
                }
            });
            #[cfg(windows)]
            {
                let (h, m, p, b) = (app.handle().clone(), mgr.clone(), pending.clone(), browser.clone());
                tauri::async_runtime::spawn(async move {
                    let r = velo_bridge::pipe::serve_from(&velo_bridge::pipe_name(), move |msg| {
                        extension::heard(&h, &m, msg.from);
                        let (work, m) = (on_bridge(h.clone(), m.clone(), p.clone(), b.clone(), msg.req), m.clone());
                        async move { waiting::with_vpn(&m, work.await) }
                    })
                    .await;
                    if let Err(e) = r {
                        logbook::error("Browser", format!("Bruecke nicht verfuegbar: {e}"));
                    }
                });
            }
            let clicknload_pending: Arc<Mutex<Vec<Grabbed>>> = Default::default();
            let (handle, incoming) = (app.handle().clone(), clicknload_pending.clone());
            app.manage(AppState { mgr, sink, pending, clicknload_pending, browser });
            tauri::async_runtime::spawn(async move {
                let refused = Mutex::new(None::<Instant>);
                if let Err(e) = clicknload::serve(move |sent| {
                    // Die Browser-Seite liefert ausschliesslich Links, keine Header.
                    let taken = sent.and_then(|text| {
                        let batch = grab(&text, None, None, Vec::new());
                        clicknload::enqueue(&mut incoming.lock().unwrap(), batch.links.len(), batch)
                    });
                    match taken {
                        Ok(()) => {
                            let _ = handle.emit("velo://clicknload", ());
                            show_main(&handle);
                        }
                        Err(text) => {
                            let _ = handle.emit("velo://notice", serde_json::json!({ "kind": "error", "text": text }));
                            // Eine aufdringliche Seite soll das Fenster nicht staendig nach vorn holen
                            let last = refused.lock().unwrap().replace(Instant::now());
                            if last.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) {
                                show_main(&handle);
                            }
                            return false;
                        }
                    }
                    true
                }).await {
                    logbook::error("Click’n’Load", format!("Port 9666 nicht verfügbar: {e}"));
                }
            });
            Ok(())
        })
        // Schliessen-Knopf legt Velo in den Tray, Downloads laufen weiter (wie IDM)
        .on_window_event(|w, e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            list,
            add_url,
            pause,
            schedule_download,
            schedule_download_pause,
            resume,
            remove,
            open_file,
            show_in_folder,
            open_folder,
            clear_list,
            remove_items,
            redownload_items,
            reload::reload_items,
            folders::existing_targets,
            pause_items,
            resume_items,
            reorder,
            pause_all,
            resume_all,
            choose_folder,
            moves::move_items,
            moves::cancel_move,
            moves::rename_item,
            moves::missing_files,
            moves::disk_space,
            archive_jobs::check_archive_parts,
            archive_jobs::test_archive,
            archive_jobs::cancel_archive,
            archive_queue::archive_jobs,
            archive_queue::start_archives,
            archive_queue::extract_archive,
            archive_queue::dismiss_archives,
            archive_passwords::archive_passwords,
            archive_passwords::remember_archive_password,
            archive_passwords::forget_archive_password,
            subscribe,
            get_settings,
            set_language,
            set_settings,
            list_interfaces,
            net_status,
            grab_links,
            check_link,
            browser_jobs,
            retry_browser_job,
            cancel_browser_job,
            take_pending,
            take_clicknload,
            checksum::check_file,
            updater::check_for_update,
            updater::install_update,
            hoster_accounts::has_pixeldrain_account,
            hoster_accounts::save_pixeldrain_account,
            hoster_accounts::remove_pixeldrain_account,
            extension::extension_status,
            extension::open_in_firefox,
            logbook::read_log,
            logbook::clear_log,
            logbook::log_error
        ])
        .build(tauri::generate_context!())
        .expect("Velo konnte nicht gestartet werden")
        .run(|_, event| {
            if let tauri::RunEvent::Exit = event {
                logbook::finish();
            }
        });
}

#[cfg(test)]
mod tests {
    /// Die Schrift ist immer hell. Folgte das Fenster einem hell eingestellten Windows, waere
    /// auch das Glas hell und nichts mehr lesbar.
    #[test]
    fn jedes_fenster_bleibt_dunkel() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let windows: Vec<tauri::utils::config::WindowConfig> =
            serde_json::from_value(conf["app"]["windows"].clone()).unwrap();
        assert!(!windows.is_empty());
        for w in windows {
            assert_eq!(w.theme, Some(tauri::Theme::Dark), "{}", w.label);
        }
    }
}
