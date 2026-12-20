use super::*;
use std::sync::atomic::Ordering;
use velo_testserver::{Config, spawn};

#[tokio::test]
async fn starttermin_und_hosterfrist_bleiben_nach_neustart_erhalten() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velo.db");
    let prefs = Settings::new(dir.path().to_path_buf());
    let server = spawn(Config::new(8192)).await;
    let scheduled_at = unix_seconds() + 600;
    let retry_at = scheduled_at + 60;
    let m = Manager::open(&db, prefs.clone()).unwrap();
    let first = m
        .add(
            &server.url("/file"),
            AddOptions {
                start: true,
                scheduled_at: Some(scheduled_at),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(first.state, State::Queued);
    assert_eq!(first.scheduled_at, Some(scheduled_at));
    assert_eq!(server.stats.requests.load(Ordering::Relaxed), 0);
    m.inner
        .store
        .lock()
        .unwrap()
        .defer(first.id, retry_at)
        .unwrap();
    drop(m);

    let m = Manager::open(&db, prefs).unwrap();
    let saved = m.get(first.id).unwrap();
    assert_eq!(saved.scheduled_at, Some(scheduled_at));
    assert_eq!(saved.retry_at, Some(retry_at));
    for elapsed in [scheduled_at - 1, scheduled_at, retry_at - 1] {
        m.fill_slots_with_clock(|| elapsed).await;
        assert_eq!(m.get(first.id).unwrap().state, State::Queued);
        assert_eq!(server.stats.requests.load(Ordering::Relaxed), 0);
    }
    m.fill_slots_with_clock(|| retry_at).await;
    assert_eq!(m.get(first.id).unwrap().state, State::Running);
    assert_eq!(m.get(first.id).unwrap().scheduled_at, None);
    assert!(server.stats.requests.load(Ordering::Relaxed) > 0);
}

#[tokio::test]
async fn termin_kann_geaendert_und_ein_geplanter_download_pausiert_werden() {
    let dir = tempfile::tempdir().unwrap();
    let server = spawn(Config::new(2048)).await;
    let m = Manager::open(
        &dir.path().join("velo.db"),
        Settings::new(dir.path().to_path_buf()),
    )
    .unwrap();
    let row = m
        .add(&server.url("/file"), AddOptions::default())
        .await
        .unwrap();
    assert_eq!(row.state, State::Paused);
    let at = unix_seconds() + 600;
    m.schedule(row.id, Some(at)).await.unwrap();
    m.schedule(row.id, Some(at + 60)).await.unwrap();
    assert_eq!(m.get(row.id).unwrap().scheduled_at, Some(at + 60));
    m.pause(row.id).await.unwrap();
    m.fill_slots_with_clock(|| at + 61).await;
    assert_eq!(m.get(row.id).unwrap().state, State::Paused);
    m.schedule(row.id, None).await.unwrap();
    assert_eq!(m.get(row.id).unwrap().state, State::Paused);
    assert_eq!(m.get(row.id).unwrap().scheduled_at, None);
    assert!(m.schedule(row.id, Some(unix_seconds() - 10)).await.is_err());
}

#[tokio::test]
async fn pausenzeit_sichert_laufenden_download_und_wird_nur_einmal_ausgefuehrt() {
    let dir = tempfile::tempdir().unwrap();
    let size = 2 * 1024 * 1024;
    let mut cfg = Config::new(size);
    cfg.throttle_bps = Some(512 * 1024);
    let server = spawn(cfg).await;
    let db = dir.path().join("velo.db");
    let m = Manager::open(&db, Settings::new(dir.path().to_path_buf())).unwrap();
    let at = unix_seconds() + 600;
    let row = m.add(&server.url("/file"), AddOptions {
        start: true, connections: Some(1), ..Default::default()
    }).await.unwrap();
    m.schedule_pause(row.id, Some(at)).await.unwrap();
    m.fill_slots_with_clock(|| at - 1).await;
    assert_eq!(m.get(row.id).unwrap().state, State::Running);
    tokio::time::timeout(Duration::from_secs(3), async {
        while !m.tick(false).iter().any(|tick| tick.id == row.id && tick.done >= 65536) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();

    m.fill_slots_with_clock(|| at).await;
    let paused = m.get(row.id).unwrap();
    assert_eq!(paused.state, State::Paused);
    assert_eq!(paused.pause_at, None);
    assert!(paused.done >= 65536 && paused.done < size);
    assert!(m.inner.store.lock().unwrap().load_checkpoint(row.id).unwrap().is_some());

    m.resume(row.id).await.unwrap();
    m.fill_slots_with_clock(|| at + 1).await;
    assert_eq!(m.get(row.id).unwrap().state, State::Running);
    m.pause(row.id).await.unwrap();
}

#[tokio::test]
async fn faelliger_pausentermin_verhindert_start_nach_neustart() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velo.db");
    let prefs = Settings::new(dir.path().to_path_buf());
    let server = spawn(Config::new(2048)).await;
    let start = unix_seconds() + 600;
    let stop = start + 60;
    let m = Manager::open(&db, prefs.clone()).unwrap();
    let row = m.add(&server.url("/file"), AddOptions {
        start: true, scheduled_at: Some(start), ..Default::default()
    }).await.unwrap();
    assert!(m.schedule_pause(row.id, Some(start)).await.is_err());
    m.schedule_pause(row.id, Some(stop)).await.unwrap();
    assert!(m.schedule(row.id, Some(stop + 1)).await.is_err());
    drop(m);

    let m = Manager::open(&db, prefs).unwrap();
    assert_eq!(m.get(row.id).unwrap().pause_at, Some(stop));
    m.fill_slots_with_clock(|| stop).await;
    let paused = m.get(row.id).unwrap();
    assert_eq!(paused.state, State::Paused);
    assert_eq!(paused.pause_at, None);
    assert_eq!(server.stats.requests.load(Ordering::Relaxed), 0);
}
