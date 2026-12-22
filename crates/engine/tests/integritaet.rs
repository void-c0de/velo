//! Eine Datei besteht nie aus zwei Fassungen und bekommt ihren Namen erst, wenn sie genau so
//! gross ist wie angekuendigt.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use velo_engine::{Download, Engine, EngineConfig, Error, ProbeInfo, Request, part_path};
use velo_testserver::{Config, TestServer, expected_sha256, expected_sha256_of, sha256_file, spawn};

const MB: u64 = 1 << 20;
const NEUES_DATUM: &str = "Fri, 18 Dec 2026 10:00:00 GMT";

fn engine() -> Engine {
    Engine::new(EngineConfig::default()).unwrap()
}

async fn probe(eng: &Engine, srv: &TestServer) -> ProbeInfo {
    eng.probe(&srv.url("/file"), &Default::default()).await.unwrap()
}

fn anfragen(srv: &TestServer) -> usize {
    srv.stats.requests.load(Ordering::SeqCst)
}

async fn ende(d: Download) -> velo_engine::Result<()> {
    tokio::time::timeout(Duration::from_secs(30), d.wait()).await.expect("Download haengt")
}

/// Server ohne ETag und Datum
fn namenlos(size: u64) -> Config {
    Config { etag: String::new(), last_modified: String::new(), ..Config::new(size) }
}

fn knoten(n: usize) -> Vec<(String, String)> {
    (0..n).map(|i| (format!("\"knoten-{i}\""), format!("Wed, 16 Dec 2026 10:{:02}:{:02} GMT", i / 60, i % 60))).collect()
}

/// Teildatei der ersten Fassung, in der `missing` fehlt
fn teildatei(dir: &tempfile::TempDir, size: u64, missing: &[(u64, u64)]) -> PathBuf {
    teildatei_von(dir, &Config::new(size), missing)
}

fn teildatei_von(dir: &tempfile::TempDir, cfg: &Config, missing: &[(u64, u64)]) -> PathBuf {
    let path = dir.path().join("a.bin");
    let mut v = vec![0; cfg.size as usize];
    cfg.fill(&mut v, 0);
    for &(a, b) in missing {
        v[a as usize..b as usize].fill(0);
    }
    std::fs::write(part_path(&path), v).unwrap();
    path
}

#[cfg(windows)]
fn sparse(path: &std::path::Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x200;
    std::fs::metadata(path).unwrap().file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE != 0
}

/// Windows bindet ISO-Dateien nicht ein, solange sie als „sparse“ markiert sind.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn fertige_dateien_sind_nicht_mehr_sparse() {
    use velo_engine::Step;
    let size = 4 * MB;
    let srv = spawn(Config::new(size)).await;
    // Neu, fortgesetzt und schon vollstaendig geladen, aber noch ohne Namen
    for rest in [None, Some(vec![(MB, 2 * MB)]), Some(vec![])] {
        let dir = tempfile::tempdir().unwrap();
        let path = teildatei(&dir, size, rest.as_deref().unwrap_or_default());
        let eng = engine();
        let info = probe(&eng, &srv).await;
        let (part, vorher) = (part_path(&path), std::sync::Arc::new(std::sync::Mutex::new(None)));
        let v = vorher.clone();
        eng.set_fault(move |s| {
            if s == Step::Sync {
                *v.lock().unwrap() = Some(sparse(&part));
            }
            Ok(())
        });
        let mut req = Request::new(info, &path);
        req.resume = rest.clone();
        ende(eng.start(req).unwrap()).await.unwrap();
        assert_eq!(*vorher.lock().unwrap(), Some(true), "{rest:?}");
        assert!(!sparse(&path), "{rest:?}");
        assert_eq!(sha256_file(&path), expected_sha256(size));
    }
}

/// Wie bei Browsern, aber ohne Adresse: Links enthalten oft Zugangsschluessel.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn fertige_dateien_sind_als_aus_dem_internet_markiert() {
    let size = 2 * MB + 5;
    for ranges in [true, false] {
        let srv = spawn(Config { ranges, ..Config::new(size) }).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        let eng = engine();
        let info = probe(&eng, &srv).await;
        ende(eng.start(Request::new(info, &path)).unwrap()).await.unwrap();
        let zone = std::fs::read_to_string(dir.path().join("a.bin:Zone.Identifier")).unwrap();
        assert_eq!(zone, "[ZoneTransfer]\r\nZoneId=3\r\n");
        assert_eq!(std::fs::metadata(&path).unwrap().len(), size);
        assert_eq!(sha256_file(&path), expected_sha256(size));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

/// Auch bei grossen Dateien darf das Fertigstellen nicht spuerbar dauern.
#[cfg(windows)]
#[test]
fn sparse_zuruecknehmen_schreibt_die_datei_nicht_neu() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gross.bin");
    let mut f = std::fs::File::create(&path).unwrap();
    velo_engine::mark_sparse(&f);
    let block = vec![7u8; 4 << 20];
    let t = std::time::Instant::now();
    for _ in 0..16 {
        f.write_all(&block).unwrap();
    }
    f.sync_all().unwrap();
    let schreiben = t.elapsed();
    assert!(sparse(&path));
    let t = std::time::Instant::now();
    velo_engine::unmark_sparse(&f);
    let dauer = t.elapsed();
    println!("64 MB: schreiben {schreiben:?}, zuruecknehmen {dauer:?}");
    assert!(!sparse(&path));
    assert!(dauer < schreiben / 2 + Duration::from_millis(50), "{dauer:?} gegen {schreiben:?}");
}

// ---- Fortsetzen: noch dieselbe Datei? ----

#[tokio::test(flavor = "multi_thread")]
async fn ohne_kennung_entscheidet_ein_kleines_stueck() {
    let size = 8 * MB;
    let missing = [(3 * MB, 4 * MB), (6 * MB, size)];
    let srv = spawn(namenlos(size)).await;
    let dir = tempfile::tempdir().unwrap();
    let path = teildatei(&dir, size, &missing);
    let eng = engine();
    let i = probe(&eng, &srv).await;
    assert_eq!((&i.etag, &i.last_modified), (&None, &None));

    let (before, sent) = (anfragen(&srv), srv.stats.bytes_sent.load(Ordering::SeqCst));
    assert!(eng.same_file(&i, &i, &Default::default(), &path, &missing).await.unwrap());
    assert_eq!(anfragen(&srv) - before, 1);
    assert!(srv.stats.bytes_sent.load(Ordering::SeqCst) - sent <= 64 * 1024);

    srv.set(Config { version: 7, ..namenlos(size) });
    assert!(!eng.same_file(&i, &i, &Default::default(), &path, &missing).await.unwrap(), "neue Fassung nicht bemerkt");
    srv.set(namenlos(size + 1));
    let r = eng.same_file(&i, &i, &Default::default(), &path, &missing).await;
    assert!(matches!(r, Err(Error::Changed)), "Groesse hat sich gerade geaendert: {r:?}");
    let groesser = probe(&eng, &srv).await;
    assert!(!eng.same_file(&groesser, &i, &Default::default(), &path, &missing).await.unwrap());
}

/// Nullen gibt es in jeder Fassung, etwa hinten in einem Datentraegerabbild.
#[tokio::test(flavor = "multi_thread")]
async fn leere_stellen_beweisen_nichts() {
    let size = 8 * MB;
    let abbild = |version| Config { zeros: vec![(4 * MB, size)], version, ..namenlos(size) };
    let srv = spawn(abbild(0)).await;
    let dir = tempfile::tempdir().unwrap();
    let missing = [(8 * MB - 10, size)];
    let path = teildatei(&dir, size, &[(4 * MB, size)]);
    let eng = engine();
    let i = probe(&eng, &srv).await;
    assert!(eng.same_file(&i, &i, &Default::default(), &path, &missing).await.unwrap());
    srv.set(abbild(1));
    assert!(!eng.same_file(&i, &i, &Default::default(), &path, &missing).await.unwrap(), "nur Nullen verglichen");
}

/// Auch eine ganz leere Probe sagt nichts: Velo sucht eine Stelle mit Inhalt. Gibt es keine,
/// bleibt offen, ob es dieselbe Datei ist, und dann wird nicht gemischt.
#[tokio::test(flavor = "multi_thread")]
async fn nur_leere_stellen_sind_kein_beweis() {
    let size = 9 * MB;
    let missing = [(6 * MB, size)];
    let neu = |c: Config| Config { etag: "\"v2\"".into(), last_modified: NEUES_DATUM.into(), ..c };
    // Leer genau dort, wo zuerst verglichen wird: bei einem und zwei Dritteln und am Ende
    let loecher = vec![(MB, 2 * MB), (3 * MB, 4 * MB), (5 * MB, 6 * MB)];
    for (was, zeros, vorher, nachher, erwartet) in [
        ("ohne Kennung, gleich", loecher.clone(), namenlos(size), namenlos(size), true),
        ("ohne Kennung, neue Fassung", loecher.clone(), namenlos(size), Config { version: 1, ..namenlos(size) }, false),
        ("neue Kennung, neue Fassung", loecher, Config::new(size), neu(Config { version: 1, ..Config::new(size) }), false),
        ("ohne Kennung, alles leer", vec![(0, 6 * MB)], namenlos(size), Config { version: 1, ..namenlos(size) }, false),
        ("neue Kennung, alles leer", vec![(0, 6 * MB)], Config::new(size), neu(Config { version: 1, ..Config::new(size) }), false),
        ("nur ETag neu, alles leer", vec![(0, 6 * MB)], Config::new(size), Config { etag: "\"v2\"".into(), version: 1, ..Config::new(size) }, false),
    ] {
        let (vorher, nachher) = (Config { zeros: zeros.clone(), ..vorher }, Config { zeros, ..nachher });
        let srv = spawn(vorher.clone()).await;
        let dir = tempfile::tempdir().unwrap();
        let path = teildatei_von(&dir, &vorher, &missing);
        let eng = engine();
        let alt = probe(&eng, &srv).await;
        srv.set(nachher);
        let jetzt = probe(&eng, &srv).await;
        let r = eng.same_file(&jetzt, &alt, &Default::default(), &path, &missing).await.unwrap();
        assert_eq!(r, erwartet, "{was}");
    }
}

/// Korrigiertes Abbild: gleiche Groesse, nur einzelne Bloecke anders. Die Stichproben koennen
/// das nicht sehen, die Kennungen schon: Alle Antworten nennen dieselbe neue Fassung.
#[tokio::test(flavor = "multi_thread")]
async fn neue_kennung_und_neues_datum_sind_eine_neue_fassung() {
    let size = 9 * MB;
    let missing = [(6 * MB, size)];
    let ohne_etag = Config { etag: String::new(), ..Config::new(size) };
    let ohne_datum = Config { last_modified: String::new(), ..Config::new(size) };
    let schwach = Config { etag: "W/\"v1\"".into(), ..Config::new(size) };
    for (was, vorher, etag, datum) in [
        ("beides neu", Config::new(size), "\"v2\"", NEUES_DATUM),
        ("schwacher ETag und Datum", schwach, "W/\"v2\"", NEUES_DATUM),
        ("nur Datum", ohne_etag, "", NEUES_DATUM),
        ("nur ETag", ohne_datum, "\"v2\"", ""),
    ] {
        let srv = spawn(vorher.clone()).await;
        let dir = tempfile::tempdir().unwrap();
        let path = teildatei_von(&dir, &vorher, &missing);
        let eng = engine();
        let alt = probe(&eng, &srv).await;
        srv.set(Config { etag: etag.into(), last_modified: datum.into(), patches: vec![(MB + 5, MB + 9), (8 * MB, 8 * MB + 1)], ..vorher });
        let jetzt = probe(&eng, &srv).await;
        let before = anfragen(&srv);
        assert!(!eng.same_file(&jetzt, &alt, &Default::default(), &path, &missing).await.unwrap(), "{was}");
        assert!(anfragen(&srv) - before <= 12, "{was}: {} Anfragen", anfragen(&srv) - before);
    }
}

/// CDN: Nur der ETag weicht ab, oder die Antworten widersprechen sich. Das Geladene bleibt.
#[tokio::test(flavor = "multi_thread")]
async fn knoten_eines_cdn_sind_keine_neue_fassung() {
    let size = 9 * MB;
    let missing = [(6 * MB, size)];
    let datum = Config::new(size).last_modified;
    let (a, b) = (("\"a\"".to_string(), datum.clone()), ("\"b\"".to_string(), NEUES_DATUM.to_string()));
    for (was, nodes) in [
        ("gleiches Datum", vec![("\"b\"".into(), datum)]),
        ("zwei Knoten", vec![a.clone(), b.clone()]),
        ("der alte antwortet selten", [vec![b; 6], vec![a.clone()]].concat()),
    ] {
        let srv = spawn(Config { nodes, ..Config::new(size) }).await;
        let dir = tempfile::tempdir().unwrap();
        let path = teildatei(&dir, size, &missing);
        let eng = engine();
        let mut jetzt = probe(&eng, &srv).await;
        while jetzt.etag.as_ref() == Some(&a.0) {
            jetzt = probe(&eng, &srv).await;
        }
        let alt = ProbeInfo { etag: Some(a.0.clone()), last_modified: Some(a.1.clone()), ..jetzt.clone() };
        assert!(eng.same_file(&jetzt, &alt, &Default::default(), &path, &missing).await.unwrap(), "{was}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn gleiche_kennung_fragt_den_server_nicht_noch_einmal() {
    let size = 2 * MB;
    let srv = spawn(Config::new(size)).await;
    let dir = tempfile::tempdir().unwrap();
    let path = teildatei(&dir, size, &[(MB, size)]);
    let eng = engine();
    let i = probe(&eng, &srv).await;
    let before = anfragen(&srv);
    assert!(eng.same_file(&i, &i, &Default::default(), &path, &[(MB, size)]).await.unwrap());
    // nur ein Datum genuegt auch
    let datum = ProbeInfo { etag: None, ..i.clone() };
    assert!(eng.same_file(&datum, &datum, &Default::default(), &path, &[(MB, size)]).await.unwrap());
    let ohne = ProbeInfo { ranges: false, ..i.clone() };
    assert!(!eng.same_file(&ohne, &i, &Default::default(), &path, &[(MB, size)]).await.unwrap());
    assert_eq!(anfragen(&srv), before);
}

/// Andere Kennung, gleicher Inhalt: anderer Knoten. Anderer Inhalt: neue Fassung.
#[tokio::test(flavor = "multi_thread")]
async fn andere_kennung_wird_am_inhalt_geprueft() {
    let size = 8 * MB;
    let missing = [(5 * MB, size)];
    let srv = spawn(Config { nodes: knoten(3), ..Config::new(size) }).await;
    let dir = tempfile::tempdir().unwrap();
    let path = teildatei(&dir, size, &missing);
    let eng = engine();
    let (a, b) = (probe(&eng, &srv).await, probe(&eng, &srv).await);
    assert_ne!(a.etag, b.etag);
    assert!(eng.same_file(&b, &a, &Default::default(), &path, &missing).await.unwrap());
    srv.set(Config { etag: "\"v2\"".into(), version: 1, ..Config::new(size) });
    let neu = probe(&eng, &srv).await;
    assert!(!eng.same_file(&neu, &a, &Default::default(), &path, &missing).await.unwrap());
}

// ---- Waehrend des Ladens ----

/// Leere Dateien und seltene Knoten: Auch dann gibt ein gesunder Download nicht auf.
#[tokio::test(flavor = "multi_thread")]
async fn cdn_mit_leerer_datei_oder_seltenem_knoten_kommt_an() {
    let size = 6 * MB;
    let mut selten = knoten(1);
    selten.extend(vec![knoten(2).remove(1); 9]);
    let gleiches_datum = |n| knoten(n).into_iter().map(|(e, _)| (e, NEUES_DATUM.to_string())).collect::<Vec<_>>();
    for (was, nodes, zeros) in [
        ("leer, zwei Knoten", knoten(2), vec![(0, size)]),
        ("leer, immer neue Kennung", knoten(5000), vec![(0, size)]),
        ("leer, gleiches Datum", gleiches_datum(5000), vec![(0, size)]),
        ("seltener Knoten", selten, vec![]),
    ] {
        let cfg = Config { nodes, zeros, throttle_bps: Some(4 * MB), ..Config::new(size) };
        let srv = spawn(cfg.clone()).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        let eng = engine();
        let d = eng.start(Request::new(probe(&eng, &srv).await, &path)).unwrap();
        ende(d).await.unwrap_or_else(|e| panic!("{was}: {e}"));
        assert_eq!(sha256_file(&path), cfg.sha256(), "{was}");
        assert!(anfragen(&srv) < 120, "{was}: {} Anfragen", anfragen(&srv));
    }
}

/// Jeder Knoten eines CDN nennt seinen eigenen ETag, manche Server sogar jedes Mal einen neuen.
/// Ein gesunder Download kommt trotzdem an, frisch und fortgesetzt.
#[tokio::test(flavor = "multi_thread")]
async fn wechselnde_etags_halten_keinen_gesunden_download_auf() {
    let size = 8 * MB;
    for n in [2, 3, 5000] {
        for missing in [None, Some(vec![(MB, 3 * MB), (5 * MB, size)])] {
            let srv = spawn(Config { nodes: knoten(n), throttle_bps: Some(4 * MB), ..Config::new(size) }).await;
            let dir = tempfile::tempdir().unwrap();
            let path = match &missing {
                Some(m) => teildatei(&dir, size, m),
                None => dir.path().join("a.bin"),
            };
            let eng = engine();
            let mut req = Request::new(probe(&eng, &srv).await, &path);
            req.resume = missing.clone();
            ende(eng.start(req).unwrap()).await.unwrap_or_else(|e| panic!("{n} Knoten, {missing:?}: {e}"));
            assert_eq!(sha256_file(&path), expected_sha256(size));
            assert!(anfragen(&srv) < 120, "{n} Knoten: {} Anfragen", anfragen(&srv));
        }
    }
}

/// Server, der `If-Range` nicht versteht und dann immer alles schickt
#[tokio::test(flavor = "multi_thread")]
async fn server_ohne_if_range_ist_kein_dateiwechsel() {
    let size = 4 * MB;
    let srv = spawn(Config::new(size)).await;
    let dir = tempfile::tempdir().unwrap();
    let path = teildatei(&dir, size, &[(MB, size)]);
    let eng = engine();
    // Der gespeicherte ETag passt nie, der Inhalt schon
    let i = ProbeInfo { etag: Some("\"alt\"".into()), last_modified: None, ..probe(&eng, &srv).await };
    let mut req = Request::new(i, &path);
    req.resume = Some(vec![(MB, size)]);
    ende(eng.start(req).unwrap()).await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(size));
}

/// Startet einen langsamen Download, tauscht unterwegs die Datei auf dem Server aus und liefert
/// Ergebnis, Pfad und die bis dahin geladenen Bereiche.
async fn austausch(vorher: Config, nachher: Config) -> (velo_engine::Result<()>, PathBuf, Vec<(u64, u64)>, tempfile::TempDir) {
    let size = vorher.size;
    // Verbindungen reissen immer wieder ab, so gibt es genug neue Anfragen
    let srv = spawn(Config { throttle_bps: Some(2 * MB), drops: 1000, drop_after: 400 * 1024, ..vorher }).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    let eng = engine();
    let d = eng.start(Request::new(probe(&eng, &srv).await, &path)).unwrap();
    while d.progress().done < size / 8 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    srv.set(Config { throttle_bps: Some(2 * MB), drops: 1000, drop_after: 400 * 1024, ..nachher });
    for _ in 0..3000 {
        if d.is_finished() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(d.is_finished(), "Download haengt");
    let mut geladen = Vec::new();
    let mut pos = 0;
    for (a, b) in d.checkpoint().await.unwrap().unwrap().into_iter().chain([(size, size)]) {
        geladen.push((pos, a));
        pos = b;
    }
    (d.wait().await, path, geladen, dir)
}

fn nur_alte_fassung(path: &Path, alt: &Config, geladen: &[(u64, u64)]) {
    let data = std::fs::read(part_path(path)).unwrap();
    for &(a, b) in geladen {
        let mut soll = vec![0; (b - a) as usize];
        alt.fill(&mut soll, a);
        assert!(data[a as usize..b as usize] == soll, "neue Fassung in {a}..{b}");
    }
    assert!(geladen.iter().any(|(a, b)| a < b));
}

#[tokio::test(flavor = "multi_thread")]
async fn austausch_waehrend_des_ladens_mischt_nie_zwei_fassungen() {
    let size = 24 * MB;
    let neu = |etag: &str| Config { etag: etag.into(), version: 9, last_modified: NEUES_DATUM.into(), ..Config::new(size) };
    // Alle 512 KiB ein paar andere Bytes: Stichproben treffen sie fast nie
    let patches: Vec<_> = (0..size / (MB / 2)).map(|i| (i * MB / 2 + 300_000, i * MB / 2 + 300_008)).collect();
    for (was, vorher, nachher) in [
        ("andere Kennung", Config::new(size), neu("\"v2\"")),
        ("schwache Kennung", Config { etag: "W/\"v1\"".into(), ..Config::new(size) }, neu("W/\"v2\"")),
        ("ohne Kennung, andere Groesse", namenlos(size), Config { version: 9, ..namenlos(size + 4096) }),
        ("gleiche Kennung, andere Groesse", Config::new(size), Config { version: 9, ..Config::new(size - 4096) }),
        ("einzelne Bloecke", Config::new(size), Config { version: 0, patches, ..neu("\"v2\"") }),
        ("leere Stellen", Config { zeros: vec![(0, size)], ..Config::new(size) }, Config { zeros: vec![], ..neu("\"v2\"") }),
        ("CDN", Config { nodes: knoten(2), ..Config::new(size) }, Config { nodes: knoten(4).split_off(2), ..neu("") }),
    ] {
        let (r, path, geladen, _dir) = austausch(vorher.clone(), nachher).await;
        assert!(matches!(r, Err(Error::Changed)), "{was}: {r:?}");
        assert!(!path.exists(), "{was}");
        nur_alte_fassung(&path, &vorher, &geladen);
    }
}

// ---- Endpruefung ----

/// Mehr oder weniger als angekuendigt, ohne Fortsetzen: nie als fertig ausgeben, nie endlos laden.
#[tokio::test(flavor = "multi_thread")]
async fn ohne_range_zaehlt_die_angekuendigte_groesse() {
    for (surplus, hoechstens) in [(5, 1), (3 * MB as i64, 1), (-5, 2), (-(MB as i64), 2)] {
        let size = 2 * MB;
        let srv = spawn(Config { ranges: false, surplus, ..Config::new(size) }).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        let eng = engine();
        let i = probe(&eng, &srv).await;
        assert_eq!(i.size, Some(size));
        let before = anfragen(&srv);
        let r = ende(eng.start(Request::new(i, &path)).unwrap()).await;
        assert!(matches!(r, Err(Error::WrongSize)), "{surplus}: {r:?}");
        assert!(!path.exists(), "{surplus}: unfertige Datei umbenannt");
        assert!(std::fs::metadata(part_path(&path)).unwrap().len() <= size, "{surplus}: ueber das Ende geschrieben");
        assert!(anfragen(&srv) - before <= hoechstens, "{surplus}: {} Versuche", anfragen(&srv) - before);
    }
}

/// Ohne Fortsetzen: Die Datei ist inzwischen anders gross.
#[tokio::test(flavor = "multi_thread")]
async fn ohne_range_neue_groesse_wird_sofort_gemeldet() {
    let srv = spawn(Config { ranges: false, ..Config::new(MB) }).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    let eng = engine();
    let i = probe(&eng, &srv).await;
    srv.set(Config { ranges: false, ..Config::new(MB + 1) });
    let r = ende(eng.start(Request::new(i, &path)).unwrap()).await;
    assert!(matches!(r, Err(Error::Changed)), "{r:?}");
    assert_eq!(anfragen(&srv), 2);
    assert!(!path.exists());
}

/// Teilantworten mit Ueberhang oder zu kurze: Die Datei stimmt trotzdem, ohne lange Pausen.
#[tokio::test(flavor = "multi_thread")]
async fn zu_lange_und_zu_kurze_teilantworten() {
    let size = 6 * MB + 77;
    for cfg in [
        Config { surplus: 100_000, ..Config::new(size) },
        Config { surplus: -100_000, ..Config::new(size) },
        Config { max_part: Some(200_000), ..Config::new(size) },
    ] {
        let was = format!("{cfg:?}");
        let srv = spawn(cfg).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        let eng = engine();
        let mut req = Request::new(probe(&eng, &srv).await, &path);
        req.connections = 2;
        let t = std::time::Instant::now();
        let d = eng.start(req).unwrap();
        // Die letzten 100 kB gibt ein Server mit -100000 nie heraus
        if was.contains("surplus: -") {
            while d.progress().done + 250_000 < size {
                assert!(!d.is_finished() && t.elapsed() < Duration::from_secs(10), "{was}: {:?}", d.progress().done);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            d.cancel();
            assert!(matches!(ende(d).await, Err(Error::Cancelled)), "{was}");
            assert!(!path.exists(), "{was}");
            continue;
        }
        ende(d).await.unwrap();
        assert_eq!(sha256_file(&path), expected_sha256(size), "{was}");
        assert!(t.elapsed() < Duration::from_secs(10), "{was}: {:?}", t.elapsed());
    }
}

/// Jemand anderes schreibt in die Teildatei: Dann stimmt die Groesse am Ende nicht.
#[tokio::test(flavor = "multi_thread")]
async fn veraenderte_teildatei_wird_nicht_umbenannt() {
    let size = 3 * MB;
    let srv = spawn(Config { throttle_bps: Some(2 * MB), ..Config::new(size) }).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    let eng = engine();
    let mut req = Request::new(probe(&eng, &srv).await, &path);
    req.connections = 2;
    let d = eng.start(req).unwrap();
    while d.progress().done < MB / 4 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    std::fs::OpenOptions::new().write(true).open(part_path(&path)).unwrap().set_len(size + 9).unwrap();
    let r = ende(d).await;
    assert!(matches!(r, Err(Error::WrongSize)), "{r:?}");
    assert!(!path.exists());
}

/// Ein kaputter Stand aus der Datenbank darf keine Luecken hinterlassen.
#[tokio::test(flavor = "multi_thread")]
async fn unsinniger_stand_wird_verworfen() {
    let size = 2 * MB;
    let srv = spawn(Config::new(size)).await;
    for resume in [vec![(MB, size + 5)], vec![(0, MB), (MB / 2, size)], vec![(MB, size), (0, 10)]] {
        let dir = tempfile::tempdir().unwrap();
        let path = teildatei(&dir, size, &[]);
        std::fs::write(part_path(&path), vec![0; size as usize]).unwrap();
        let eng = engine();
        let mut req = Request::new(probe(&eng, &srv).await, &path);
        req.resume = Some(resume.clone());
        ende(eng.start(req).unwrap()).await.unwrap();
        assert_eq!(sha256_file(&path), expected_sha256(size), "{resume:?}");
    }
}

#[test]
fn testserver_kennt_zwei_fassungen() {
    assert_ne!(expected_sha256(1000), expected_sha256_of(1000, 9));
    assert_eq!(expected_sha256(1000), expected_sha256_of(1000, 0));
}
