//! Warten ohne Haenger: Datenbank, Platte und Adapter blockieren nie das Fenster, und jede
//! Wartezeit hat ein Ende.

use std::future::Future;
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::time::Instant;
use velo_bridge::Reply;
use velo_core::Manager;

use crate::{Res, err};

/// So lange wartet der Browser hoechstens auf das Anlegen. Die Pipe gibt nach 30 s auf, dann
/// wuerde er die Datei selbst laden, waehrend Velo sie auch noch holt.
pub const REPLY_LIMIT: Duration = Duration::from_secs(15);
const ADAPTER_LIMIT: Duration = Duration::from_secs(3);

/// Fuehrt Blockierendes abseits von Fenster und Netzwerk aus.
pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Res<T> {
    tokio::task::spawn_blocking(f).await.map_err(err)
}

/// Adapterabfrage mit Zeitlimit. Haengende Abfragen laufen weiter, deshalb nur wenige zugleich.
pub async fn adapters<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Res<T> {
    static SLOTS: Semaphore = Semaphore::const_new(4);
    adapters_within(ADAPTER_LIMIT, &SLOTS, f).await
}

async fn adapters_within<T: Send + 'static>(
    limit: Duration,
    slots: &'static Semaphore,
    f: impl FnOnce() -> T + Send + 'static,
) -> Res<T> {
    let query = async {
        let slot = slots.acquire().await.map_err(err)?;
        blocking(move || {
            let _slot = slot;
            f()
        })
        .await
    };
    tokio::time::timeout(limit, query).await.map_err(|_| "Die Netzwerkadapter antworten nicht.".to_string())?
}

/// `Manager::net_guard` ohne Haenger. Antworten die Adapter nicht, gilt das VPN als getrennt.
pub async fn net_guard(mgr: &Manager) -> Res<()> {
    if mgr.settings().interface.is_none() {
        return Ok(());
    }
    let m = mgr.clone();
    adapters(move || m.net_guard().map_err(err)).await?
}

/// Sagt der Erweiterung mit jeder Antwort, ob ein VPN gewaehlt ist. Sie braucht das, sobald
/// weder Velo noch der Native Host antworten.
pub fn with_vpn(mgr: &Manager, reply: Reply) -> Reply {
    Reply { vpn: Some(mgr.settings().interface.is_some()), ..reply }
}

/// Antwort von `work`. Dauert es laenger als bis `deadline`, gilt der Auftrag als angenommen:
/// `work` laeuft weiter, und ein spaeterer Fehler geht an `late`.
pub async fn reply_by(
    deadline: Instant,
    work: impl Future<Output = Reply> + Send + 'static,
    late: impl FnOnce(String) + Send + 'static,
) -> Reply {
    let done = |r: Result<Reply, tokio::task::JoinError>| r.unwrap_or_else(|_| Reply::err("Interner Fehler"));
    let mut task = tokio::spawn(work);
    if let Ok(r) = tokio::time::timeout_at(deadline, &mut task).await {
        return done(r);
    }
    tokio::spawn(async move {
        let r = done(task.await);
        if !r.ok {
            late(r.error.unwrap_or_default());
        }
    });
    Reply::ok()
}

/// Beendet Velo nach `save`, spaetestens nach `limit` mit `force`. Ein eigener Thread passt auf,
/// denn `save` kann auch die Threads blockieren, auf denen ein Zeitlimit laufen wuerde.
pub fn quit(
    limit: Duration,
    save: impl Future<Output = ()> + Send + 'static,
    exit: impl FnOnce() + Send + 'static,
    force: impl FnOnce() + Send + 'static,
) {
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        force();
    });
    tauri::async_runtime::spawn(async move {
        let _ = tokio::time::timeout(limit * 2 / 3, save).await;
        exit();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const SHORT: Duration = Duration::from_millis(100);

    fn late() -> (impl FnOnce(String) + Send + 'static, tokio::sync::oneshot::Receiver<String>) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        (move |e| { let _ = tx.send(e); }, rx)
    }

    async fn after(secs: u64, r: Reply) -> Reply {
        tokio::time::sleep(Duration::from_secs(secs)).await;
        r
    }

    #[tokio::test(start_paused = true)]
    async fn schnelle_antwort_kommt_unveraendert_an() {
        for r in [Reply::ok(), Reply::err("kaputt"), Reply::blocked("VPN fehlt")] {
            let (f, rx) = late();
            assert_eq!(reply_by(Instant::now() + REPLY_LIMIT, after(5, r.clone()), f).await, r);
            assert!(rx.await.is_err(), "keine zweite Meldung");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn langsames_anlegen_gilt_als_angenommen_und_laeuft_weiter() {
        let start = Instant::now();
        let (f, rx) = late();
        let r = reply_by(start + REPLY_LIMIT, after(60, Reply::err("Server weg")), f).await;
        assert!(r.ok);
        assert_eq!(start.elapsed().as_secs(), 15);
        assert_eq!(rx.await.unwrap(), "Server weg");
        assert_eq!(start.elapsed().as_secs(), 60);
    }

    #[tokio::test(start_paused = true)]
    async fn spaeter_erfolg_meldet_keinen_fehler() {
        let (f, rx) = late();
        assert!(reply_by(Instant::now() + REPLY_LIMIT, after(60, Reply::ok()), f).await.ok);
        assert!(rx.await.is_err());
    }

    #[tokio::test]
    async fn jede_antwort_nennt_die_vpn_wahl() {
        let dir = tempfile::tempdir().unwrap();
        let mgr = Manager::open(&dir.path().join("velo.db"), velo_core::Settings::new(dir.path().into())).unwrap();
        assert_eq!(with_vpn(&mgr, Reply::ok()), Reply { vpn: Some(false), ..Reply::ok() });
        let interface = Some("Velo-Test-gibt-es-nicht".into());
        mgr.set_settings(velo_core::Settings { interface, ..mgr.settings() }).await.unwrap();
        for r in [Reply::ok(), Reply::err("HTTP 403"), Reply::blocked("VPN fehlt")] {
            assert_eq!(with_vpn(&mgr, r.clone()), Reply { vpn: Some(true), ..r });
        }
    }

    /// Native Host und App muessen denselben Datenordner meinen.
    #[test]
    fn datenordner_passt_zur_kennung_der_app() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], velo_bridge::vpn::APP);
    }

    #[tokio::test]
    async fn haengende_adapter_haben_ein_zeitlimit() {
        static SLOTS: Semaphore = Semaphore::const_new(1);
        let start = std::time::Instant::now();
        assert_eq!(adapters_within(Duration::from_secs(5), &SLOTS, || 7).await, Ok(7));
        let (release, hang) = mpsc::channel::<()>();
        let stuck = move || hang.recv_timeout(Duration::from_secs(5)).is_ok();
        assert!(adapters_within(SHORT, &SLOTS, stuck).await.is_err());
        assert!(adapters_within(SHORT, &SLOTS, || ()).await.is_err(), "haengende Abfragen stapeln sich nicht");
        assert!(start.elapsed() < Duration::from_secs(3));
        drop(release);
        assert_eq!(adapters_within(Duration::from_secs(5), &SLOTS, || 8).await, Ok(8));
    }

    fn quit_events(save: impl Future<Output = ()> + Send + 'static) -> mpsc::Receiver<&'static str> {
        let (tx, rx) = mpsc::channel();
        let t = tx.clone();
        quit(Duration::from_millis(900), save, move || { let _ = tx.send("sauber"); }, move || { let _ = t.send("hart"); });
        rx
    }

    #[test]
    fn beenden_sichert_und_geht_dann() {
        assert_eq!(quit_events(async {}).recv_timeout(Duration::from_millis(600)), Ok("sauber"));
    }

    #[test]
    fn beenden_geht_auch_wenn_das_sichern_haengt() {
        // wartet sauber: das Zeitlimit greift
        assert_eq!(quit_events(std::future::pending()).recv_timeout(Duration::from_secs(3)), Ok("sauber"));
        // blockiert den Thread: nur der harte Ausstieg hilft
        let stuck = async { std::thread::sleep(Duration::from_secs(4)) };
        assert_eq!(quit_events(stuck).recv_timeout(Duration::from_secs(3)), Ok("hart"));
    }
}
