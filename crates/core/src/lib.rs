//! Download-Manager ueber Engine und Store.
//!
//! - Warteschlange mit max. parallelen Downloads
//! - Pause/Fortsetzen (mit Checkpoint, auch ueber Neustarts hinweg)
//! - Checkpoint alle 3 Sekunden in SQLite (jeder zwingt die Platte zum Schreiben)
//! - Live-Status (`Tick`) fuer die Oberflaeche, ca. 30x pro Sekunde
//!
//! Ohne Tauri-Abhaengigkeit, damit alles per `cargo test` pruefbar ist.

mod access;
mod auto;
mod crowd;
mod refresh;
mod relocate;
mod room;
pub mod trace;
mod later;
mod rescue;
mod tidy;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use velo_engine::{Download, Engine, EngineConfig, ProbeInfo, Refusal, Request, SegView, Step};
pub use access::Access;
pub use relocate::{MoveView, Moved};
pub use room::{RESERVE, drive};
pub use rescue::Trouble;
pub use velo_store::State;
use velo_store::{DownloadRow, NewDownload, Store};

use later::{End, Loaded};
use tidy::Rest;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Engine(#[from] velo_engine::Error),
    #[error(transparent)]
    Store(#[from] velo_store::Error),
    #[error("Dateifehler: {0}")]
    Io(#[from] std::io::Error),
    /// Kill-Switch aktiv: gewaehlte Netzwerkschnittstelle fehlt.
    #[error("{0}")]
    Network(String),
    /// Filehoster-Seite nicht aufloesbar (geloescht, geaendert, Liste statt Datei)
    #[error("{0}")]
    Hoster(String),
    /// Server oder Seite nicht erreichbar: kann sich von selbst erledigen
    #[error("{0}")]
    Unreachable(String),
    #[error("Hoster bittet um eine Wartezeit von {0} s")]
    HosterWait(u64),
    /// Hoster ausgelastet. Eine genannte Zeit (s) ist hier keine Frist.
    #[error("{reason}")]
    HosterBusy { reason: String, retry_after: Option<u64> },
    #[error("{0}")]
    Schedule(String),
    /// Wartet, bis Platz ist. `bytes` braucht der Download selbst noch.
    #[error("Wartet auf Platz auf {drive} (es fehlen {missing:.1} GB)")]
    Space { drive: String, missing: f64, bytes: u64 },
    /// Verschieben oder Umbenennen geht gerade nicht
    #[error("{0}")]
    Move(String),
    #[error("Auf dem Server liegt jetzt eine andere Datei: {new} statt {old} Bytes. Das Geladene bleibt erhalten, „Neu laden“ holt die neue Datei.")]
    OtherSize { old: u64, new: u64 },
    #[error("Der Server liefert jetzt „{new}“ statt „{old}“. Bitte den Link prüfen.")]
    OtherPart { old: String, new: String },
    /// Ob der frische Link zum Geladenen gehoert, laesst sich nicht belegen
    #[error("Der frische Link passt nicht sicher zu dem, was schon geladen ist. Es bleibt erhalten, „Neu laden“ beginnt von vorn.")]
    NotSame,
    /// Beim Hinzufuegen antwortete der Server nicht, erst jetzt ist klar: Die Datei gibt es schon
    #[error("{THERE}")]
    There,
    /// Download startet erst im Browser (JavaScript, Captcha, Anmeldung)
    #[error("{}", browser_hint(*.captcha))]
    Browser { captcha: bool },
}
pub type Result<T> = std::result::Result<T, Error>;

fn browser_hint(captcha: bool) -> &'static str {
    if captcha {
        "Der Hoster verlangt ein Captcha. Velo holt die Datei über deinen Browser."
    } else {
        "Der Download startet erst im Browser. Velo holt die Datei über deinen Browser."
    }
}

/// Aufgeloester Link: echte Datei-Adresse mit passenden Headern und Server-Infos.
#[derive(Clone)]
struct Located {
    headers: Vec<(String, String)>,
    filename: Option<String>,
    info: ProbeInfo,
}

/// So lange gilt eine Aufloesung, damit Pruefen, Hinzufuegen und Starten nicht dreimal warten.
const LOCATED_TTL: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkStatus {
    Online,
    Offline,
    Limited,
    Captcha,
    /// Geht nur ueber den Browser des Nutzers
    Browser,
    /// Erkannt, aber das Modul (Video, Torrent, Hoster) fehlt noch.
    Unsupported,
}

/// Ergebnis der Online-Pruefung eines Links (LinkGrabber).
#[derive(Clone, Debug, Serialize)]
pub struct LinkCheck {
    pub url: String,
    pub kind: velo_links::Kind,
    pub status: LinkStatus,
    pub size: Option<u64>,
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub resumable: bool,
    pub message: Option<String>,
    /// Dateien eines Hoster-Ordners/einer Liste (einzeln hinzufuegen)
    pub children: Vec<velo_hosters::Resolved>,
    pub retry_at: Option<i64>,
    /// `children` sind Funde auf einer Webseite: anzeigen, aber nicht vorauswaehlen
    pub optional: bool,
}

/// Eintrag fuer die Liste in der Oberflaeche.
#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub id: i64,
    pub url: String,
    pub filename: String,
    pub path: String,
    pub size: Option<u64>,
    pub done: u64,
    pub state: State,
    pub error: Option<String>,
    pub resumable: bool,
    pub category: Option<String>,
    pub created_at: i64,
    pub retry_at: Option<i64>,
    pub scheduled_at: Option<i64>,
    pub pause_at: Option<i64>,
    pub position: i64,
    pub finished_at: Option<i64>,
}

/// Was beim Entfernen mit fertigen Dateien geschieht. Angefangenes geht immer mit: Ohne
/// Eintrag kann es niemand mehr fortsetzen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileMode {
    #[default]
    Keep,
    Trash,
    Delete,
}

/// Was mit fertig geladenen Archiven geschieht.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Unpack {
    #[default]
    Ask,
    Auto,
    Never,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NotRemoved {
    pub id: i64,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Removed {
    pub removed: Vec<i64>,
    pub failed: Vec<NotRemoved>,
}

impl From<&DownloadRow> for Item {
    fn from(r: &DownloadRow) -> Self {
        Self {
            id: r.id,
            url: r.url.clone(),
            // echter Dateiname (eigener Name oder " (1)"-Zusatz), nicht der vom Server
            filename: r
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| r.info.filename.clone()),
            path: r.path.to_string_lossy().into_owned(),
            size: r.info.size,
            done: r.done_bytes,
            state: r.state,
            error: r.error.clone(),
            resumable: r.info.ranges,
            category: r.category.clone(),
            created_at: r.created_at,
            retry_at: r.retry_at,
            scheduled_at: r.scheduled_at,
            pause_at: r.pause_at,
            position: r.position,
            finished_at: r.finished_at,
        }
    }
}

/// Live-Update eines laufenden (oder gerade beendeten) Downloads.
#[derive(Clone, Debug, Serialize)]
pub struct Tick {
    pub id: i64,
    pub state: State,
    pub done: u64,
    pub total: Option<u64>,
    /// Bytes pro Sekunde (geglaettet).
    pub speed: f64,
    pub connections: usize,
    /// Nur jedes 6. Update (ca. 5x/s), spart Daten.
    pub segments: Option<Vec<SegView>>,
    pub error: Option<String>,
}

/// Was [`Manager::add_or_reuse`] getan hat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Added {
    New,
    /// Angefangenen Download fortgesetzt
    Resumed,
    /// Schon fertig oder schon in Arbeit
    Already,
}

#[derive(Clone, Debug, Default)]
pub struct AddOptions {
    pub scheduled_at: Option<i64>,
    pub retry_at: Option<i64>,
    pub dir: Option<PathBuf>,
    pub filename: Option<String>,
    pub connections: Option<u32>,
    pub category: Option<String>,
    /// `false` = nur in die Liste, nicht starten.
    pub start: bool,
    /// Zusaetzliche Header, z. B. Cookie/Referer/User-Agent aus dem Browser.
    /// Werden gespeichert und bei jedem Fortsetzen wieder mitgeschickt.
    pub headers: Vec<(String, String)>,
    /// Genau `dir`/`filename` ersetzen, auch wenn es die Datei woanders schon gibt.
    /// Die alte bleibt liegen, bis die neue vollstaendig ist.
    pub replace: bool,
    /// Der Nutzer hat genau diesen Namen gewaehlt: Tarnende Zeichen bleiben, sonst waere es eine andere Datei.
    pub exact_name: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    pub download_dir: PathBuf,
    pub max_parallel: usize,
    pub connections: u32,
    /// Nur ueber diese Netzwerkschnittstelle laden (z. B. VPN-Adapter). Fehlt sie,
    /// stoppt alles (Kill-Switch) statt ueber die normale Leitung weiterzuladen.
    #[serde(default)]
    pub interface: Option<String>,
    /// Fenster-Effekt: "mica", "mica-alt" oder "acrylic".
    #[serde(default = "default_effect")]
    pub window_effect: String,
    /// Mit Windows starten (minimiert im Tray). Fehlt die Angabe, stammt sie aus einer alten
    /// Version, da war es an. Neue Installationen: aus.
    #[serde(default = "yes")]
    pub autostart: bool,
    /// Mehr Downloads als `max_parallel` starten, solange es das Gesamttempo erhoeht.
    #[serde(default = "yes")]
    pub auto_parallel: bool,
    /// Sprache der Oberflaeche: "auto" (wie Windows), "de" oder "en".
    #[serde(default = "auto_language")]
    pub language: String,
    /// Tempolimit fuer alles zusammen in Bytes/s, 0 = unbegrenzt.
    #[serde(default)]
    pub limit_bps: u64,
    /// PC nicht schlafen lassen, solange geladen oder entpackt wird.
    #[serde(default = "yes")]
    pub keep_awake: bool,
    /// Windows-Benachrichtigung, wenn alles fertig ist oder etwas fehlschlaegt.
    #[serde(default = "yes")]
    pub notify: bool,
    /// Fertige Archive entpacken: fragen, von selbst oder nie.
    #[serde(default)]
    pub unpack: Unpack,
    /// Was nach fehlerfreiem Entpacken mit den Archivteilen geschieht.
    #[serde(default)]
    pub after_unpack: FileMode,
    /// Aussehen der Oberflaeche und Fenster-Effekte.
    #[serde(default)]
    pub look: Look,
}

/// Das gewaehlte Theme und was der Nutzer daran getauscht hat. Welche Bausteine es gibt, weiss nur die
/// Oberflaeche (`themes/blocks.ts`), hier wird nichts davon geprueft.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Look {
    pub theme: String,
    /// Baustein -> Wert, nur selbst getauschte
    pub own: std::collections::BTreeMap<String, String>,
    /// Eigene, unter einem Namen gespeicherte Themes
    pub saved: Vec<SavedLook>,
    /// Bewegte Hintergruende: "full", "calm" oder "still"
    pub motion: String,
    /// Fenster wackelt beim Ziehen
    pub wobble: bool,
    /// Flaschengeist beim Minimieren
    pub genie: bool,
    /// Verbrennt beim Schliessen
    pub burn: bool,
}

/// Eigenes Theme: ein fertiges samt den selbst getauschten Bausteinen.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SavedLook {
    pub name: String,
    pub theme: String,
    pub own: std::collections::BTreeMap<String, String>,
}

impl Default for Look {
    fn default() -> Self {
        Self { theme: "standard".into(), own: Default::default(), saved: Vec::new(), motion: "full".into(), wobble: false, genie: false, burn: false }
    }
}

fn auto_language() -> String {
    "auto".into()
}

fn yes() -> bool {
    true
}

fn default_effect() -> String {
    "acrylic".into()
}

impl Settings {
    pub fn new(download_dir: PathBuf) -> Self {
        Self { download_dir, max_parallel: 4, connections: 8, interface: None, window_effect: default_effect(), autostart: false, auto_parallel: true, language: auto_language(), limit_bps: 0, keep_awake: true, notify: true, unpack: Unpack::Ask, after_unpack: FileMode::Keep, look: Look::default() }
    }
}

/// Zustand der Schnittstellen-Bindung fuer die Oberflaeche.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct NetStatus {
    pub interface: Option<String>,
    /// Aktuell gebundene Adresse.
    pub ip: Option<IpAddr>,
    /// Kill-Switch aktiv: Schnittstelle gewaehlt, aber nicht verbunden.
    pub blocked: bool,
}

type Resolver = Arc<dyn Fn(&str) -> Option<IpAddr> + Send + Sync>;

/// Siehe `remember_aside`
const ASIDE_KEY: &str = "ersetzen";
const SETTINGS_KEY: &str = "settings";
/// Steht in jeder Datenbank, die seit „Autostart nur auf Wunsch“ neu angelegt wurde
const ASKS_AUTOSTART_KEY: &str = "autostart-auf-wunsch";
/// So lange (s) wartet ein zusaetzlich gestarteter Download, wenn der Server gerade ablehnt.
const EXTRA_RETRY: u64 = 60;

struct Running {
    dl: Download,
    path: PathBuf,
    /// Reihenfolge der Starts (hoeher = spaeter gestartet)
    serial: u64,
    last_received: u64,
    last_at: Instant,
    speed: f64,
}

struct Inner {
    engine: Engine,
    store: Mutex<Store>,
    /// Reihenfolge der Sperren: starting, running, store.
    running: Mutex<HashMap<i64, Running>>,
    /// Starts, die noch auf den Server warten. Blockieren weder einander noch Pause/Entfernen.
    starting: Mutex<HashMap<i64, (u64, tokio::task::AbortHandle)>>,
    serial: std::sync::atomic::AtomicU64,
    /// Nach Netzfehlern: warten, dann von selbst weiter. Zuletzt sperren, nie darin warten.
    retries: Mutex<HashMap<i64, Retry>>,
    /// Von Hand gestartet: bekommt den naechsten freien Platz, egal wer `launch` zuerst ruft
    prefer: Mutex<Option<i64>>,
    trash: Mutex<Trash>,
    /// Dateien gerade in Arbeit (Start oeffnet sie, Halt sichert den Stand): so lange weder
    /// starten noch loeschen. Wert: fuer einen Start vorgemerkter Platz. Nach `running` sperren.
    busy: Mutex<HashMap<i64, Option<(PathBuf, u64)>>>,
    /// Aus `running` genommen, aber Abbruch oder Sichern dauert noch: So lange ist der Platz
    /// belegt. Darin nichts anderes sperren.
    halting: Mutex<HashSet<i64>>,
    /// Beim Anhalten fertig geworden, der naechste `tick` meldet es
    ended: Mutex<Vec<Tick>>,
    /// Von der Datenbank noch nicht angenommen. Nach `store` sperren.
    later: Mutex<later::Later>,
    /// Nie zwei Wechsel der Bindung zugleich. Zuerst sperren.
    rebind: Mutex<()>,
    /// Zwischenstand wird gerade gesichert
    saving: std::sync::atomic::AtomicBool,
    settings: Mutex<Settings>,
    queue: tokio::sync::Mutex<()>,
    auto: Mutex<auto::Auto>,
    net: Mutex<NetStatus>,
    resolver: Mutex<Resolver>,
    /// Hoster-Adressen -> Testserver (nur Tests)
    hoster_overrides: Mutex<Vec<(String, String)>>,
    pixeldrain_auth: Mutex<Option<velo_engine::header::HeaderValue>>,
    /// Cookies zu fertigen Dateien, die der Nutzer noch einmal angeklickt hat: fuer "Trotzdem neu
    /// laden". Stehen nie in der Datenbank. Zuletzt sperren.
    offered: Mutex<HashMap<i64, Vec<(String, String)>>>,
    /// „Neu laden“ gewaehlt. Das Geladene verfaellt erst, wenn der Server die Datei liefert.
    /// Zuletzt sperren.
    anew: Mutex<HashSet<i64>>,
    /// Server, die Velo selbst belegt. Darin nur die Engine fragen.
    crowd: Mutex<crowd::Crowds>,
    /// Abgelaufene Links. Zuletzt sperren.
    refresh: Mutex<refresh::Refresh>,
    free: Mutex<room::FreeSpace>,
    /// Passt nicht auf das Laufwerk und wartet. Darin nichts anderes sperren.
    no_space: Mutex<HashMap<i64, room::Need>>,
    /// Umzuege, auch wartende. Darin nichts anderes sperren.
    moves: Mutex<HashMap<i64, Arc<relocate::Move>>>,
    /// Es wird immer nur eine Datei auf einmal verschoben
    turn: tokio::sync::Mutex<()>,
    /// Unterbrochene Umzuege: nicht starten, bis klar ist, wo die Daten liegen
    away: Mutex<HashSet<i64>>,
    /// An diesen Dateien arbeitet gerade ein Umzug oder das Aufraeumen danach
    mending: Mutex<HashSet<i64>>,
    tending: std::sync::atomic::AtomicBool,
    probe: Mutex<relocate::Probe>,
    /// Frisch aufgeloeste Links (nur allgemeiner Aufloeser)
    located: Mutex<HashMap<String, (Instant, Located)>>,
}

#[derive(Clone)]
pub struct Manager {
    inner: Arc<Inner>,
}

/// Haelt einen Eintrag in `busy`, bis er wegfaellt.
struct Busy {
    inner: Arc<Inner>,
    id: i64,
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.inner.halting.lock().unwrap().remove(&self.id);
        self.inner.busy.lock().unwrap().remove(&self.id);
    }
}

impl LinkCheck {
    fn fill(&mut self, info: &ProbeInfo, name: Option<String>) {
        self.status = LinkStatus::Online;
        self.size = info.size;
        self.resumable = info.ranges;
        self.filename = name.or_else(|| Some(info.filename.clone()));
        self.content_type = info.content_type.clone();
    }

    /// Webseite ohne Download. Bei einer Videoseite war sicher das Video gemeint: deutlich sagen.
    fn page(&mut self, info: &ProbeInfo) {
        if self.kind == velo_links::Kind::Video {
            self.filename = Some(info.filename.clone());
            self.message = Some("Velo findet auf dieser Videoseite keine Datei zum Laden.".into());
        } else {
            self.kind = velo_links::Kind::Page;
            self.fill(info, None);
        }
    }

    fn via_browser(&mut self, captcha: bool, filename: Option<String>) {
        self.kind = velo_links::Kind::Hoster;
        self.status = if captcha { LinkStatus::Captcha } else { LinkStatus::Browser };
        self.filename = filename;
        self.message = Some(browser_hint(captcha).into());
    }

    fn failed(&mut self, e: velo_hosters::Error) {
        if let velo_hosters::Error::Limited { retry_after: Some(seconds) } = &e {
            self.retry_at = Some(retry_deadline(*seconds));
        }
        self.status = match e {
            velo_hosters::Error::Limited { .. } => LinkStatus::Limited,
            velo_hosters::Error::Captcha => LinkStatus::Captcha,
            _ => LinkStatus::Offline,
        };
        self.message = Some(e.to_string());
    }
}

fn is_html(info: &ProbeInfo) -> bool {
    info.content_type.as_deref().is_some_and(|t| {
        let t = t.to_ascii_lowercase();
        t.starts_with("text/html") || t.starts_with("application/xhtml")
    })
}

/// Lohnt sich die Suche auf der Seite? Die erste Abfrage laeuft ohne Cookies: merkt sich eine
/// Seite die Datei im Cookie, kommt hier 404, obwohl es sie gibt. Schutzseiten: 403/503.
fn maybe_page(first: &velo_engine::Result<ProbeInfo>) -> bool {
    match first {
        Ok(info) => is_html(info),
        Err(velo_engine::Error::Status(400..=499) | velo_engine::Error::Throttled(Refusal { status: 503, .. })) => true,
        Err(velo_engine::Error::Crowded(c)) => c.refusal.status == 503,
        Err(_) => false,
    }
}

fn is_html_url(url: &str) -> bool {
    velo_engine::reqwest::Url::parse(url)
        .ok()
        .and_then(|u| velo_links::file_extension(u.path()))
        .is_some_and(|e| matches!(e.as_str(), "htm" | "html" | "xhtml"))
}

fn many_files(n: usize) -> Error {
    Error::Hoster(format!("Link enthält {n} Dateien: bitte im LinkGrabber einzeln hinzufügen"))
}

fn hoster_error(e: velo_hosters::Error) -> Error {
    match e {
        velo_hosters::Error::Limited { retry_after: Some(seconds) } => Error::HosterWait(seconds),
        velo_hosters::Error::Captcha => Error::Browser { captcha: true },
        velo_hosters::Error::Busy { retry_after, .. } => {
            Error::HosterBusy { reason: e.to_string(), retry_after: Some(retry_after) }
        }
        e if e.is_busy() => Error::HosterBusy { reason: e.to_string(), retry_after: None },
        velo_hosters::Error::Network(_) => Error::Unreachable(e.to_string()),
        _ => Error::Hoster(e.to_string()),
    }
}

/// Keine Verbindung oder unterwegs abgerissen. Antworten des Servers gehoeren nicht dazu.
fn lost_connection(e: &velo_engine::Error) -> bool {
    use velo_engine::Error as E;
    match e {
        E::Http(e) => !e.is_builder() && !e.is_redirect() && e.status().is_none(),
        E::Timeout | E::Incomplete => true,
        _ => false,
    }
}

const OFFLINE: &str = "Keine Verbindung. Velo versucht es von selbst weiter.";
/// So oft ohne ein einziges neues Byte, zusammen etwa vier Stunden. Danach gilt es als Fehler.
const MAX_TRIES: u32 = 50;

const THERE: &str = "Diese Datei gibt es hier schon. Mit „Fortsetzen“ lädt Velo sie trotzdem noch einmal.";
const BUSY: &str = "Der Server ist gerade ausgelastet. Velo versucht es von selbst weiter.";
const STILL_BUSY: &str = "Der Server war bei jedem Versuch ausgelastet. Versuche es später noch einmal.";
/// So oft lehnt ein Server ohne ein neues Byte ab, ohne Zeitangabe zusammen etwa sieben Stunden.
const MAX_BUSY: u32 = 20;
/// Laenger (s) wartet Velo nie, egal was der Server nennt.
const MAX_WAIT: u64 = 24 * 60 * 60;

/// Ist der Server nur ausgelastet? Innen die Wartezeit, die er nennt.
fn busy_server(e: &velo_engine::Error) -> Option<Option<u64>> {
    e.refusal().map(|r| r.retry_after)
}

impl Error {
    fn busy(&self) -> Option<Option<u64>> {
        match self {
            Error::Engine(e) => busy_server(e),
            Error::HosterBusy { retry_after, .. } => Some(*retry_after),
            _ => None,
        }
    }

    fn is_lost(&self) -> bool {
        match self {
            Error::Engine(e) => lost_connection(e),
            Error::Unreachable(_) => true,
            _ => false,
        }
    }

    /// Belegt Velo den Server selbst? Dann so viele Sekunden warten: Es liegt nicht am Server,
    /// deshalb waechst der Abstand nicht, und es zaehlt nicht als Versuch.
    fn crowded(&self) -> Option<u64> {
        match self {
            Error::Engine(e) if e.is_crowded() => Some(busy_server(e).flatten().unwrap_or(0).max(EXTRA_RETRY)),
            _ => None,
        }
    }
}

/// Pause (s) nach der `tries`-ten Ablehnung in Folge. Nennt der Server immer wieder eine kurze
/// Zeit, wird der Abstand trotzdem groesser.
fn busy_wait(tries: u32, named: Option<u64>) -> u64 {
    let grown = |tries: u32| (30u64 << tries.saturating_sub(1).min(6)).min(30 * 60);
    match named {
        Some(s) if tries <= 1 => s,
        Some(s) => s.max(grown(tries - 1)),
        None => grown(tries),
    }
}

/// Naechster Versuch nach einem Netzfehler
struct Retry {
    at: Instant,
    tries: u32,
    /// Ablehnungen wegen Ueberlastung in Folge, zaehlen fuer sich
    busy: u32,
}

impl Manager {
    pub fn open(db: &Path, settings: Settings) -> Result<Self> {
        let new = !db.exists();
        let store = Store::open(db)?;
        if new {
            store.set_kv(ASKS_AUTOSTART_KEY, "1")?;
        }
        // Frueher war Autostart ohne eigene Einstellung an: Dabei bleibt es fuer alle, die Velo schon haben
        let before = store.get_kv(ASKS_AUTOSTART_KEY)?.is_none();
        store.recover_after_crash()?;
        tidy::clean_up(&store)?;
        Self::with_store(store, Settings { autostart: settings.autostart || before, ..settings })
    }

    /// `defaults` gelten nur, solange noch keine Einstellungen gespeichert sind.
    pub fn with_store(store: Store, defaults: Settings) -> Result<Self> {
        let settings = match store.get_kv(SETTINGS_KEY)? {
            Some(json) => rescue::read_settings(&json, defaults),
            None => defaults,
        };
        let away = relocate::interrupted(&store)?;
        let carried = store.list()?.iter().filter(|r| r.state == State::Queued).map(|r| r.id).collect();
        let refresh = refresh::Refresh::new(carried, &store)?;
        let m = Self {
            inner: Arc::new(Inner {
                engine: Engine::new(EngineConfig::default())?,
                auto: Mutex::new(auto::Auto::new(settings.max_parallel)),
                store: Mutex::new(store),
                running: Default::default(),
                starting: Default::default(),
                halting: Default::default(),
                serial: Default::default(),
                retries: Default::default(),
                prefer: Default::default(),
                trash: Mutex::new(Arc::new(velo_engine::disk::trash)),
                busy: Default::default(),
                ended: Default::default(),
                later: Default::default(),
                rebind: Default::default(),
                saving: Default::default(),
                settings: Mutex::new(settings),
                queue: Default::default(),
                net: Default::default(),
                resolver: Mutex::new(Arc::new(velo_engine::net::resolve)),
                hoster_overrides: Default::default(),
                pixeldrain_auth: Default::default(),
                offered: Default::default(),
                anew: Default::default(),
                crowd: Default::default(),
                refresh: Mutex::new(refresh),
                free: Mutex::new(Arc::new(velo_engine::disk::free_space)),
                no_space: Default::default(),
                moves: Default::default(),
                turn: Default::default(),
                away: Mutex::new(away),
                mending: Default::default(),
                tending: Default::default(),
                probe: Default::default(),
                located: Default::default(),
            }),
        };
        m.apply_limit();
        // Sofort binden bzw. sperren, damit vor der ersten Pruefung nichts ungebunden laeuft
        m.apply_network();
        Ok(m)
    }

    /// Ersetzt den Papierkorb (fuer Tests).
    pub fn set_trash(&self, f: impl Fn(&[PathBuf]) -> Vec<std::result::Result<(), String>> + Send + Sync + 'static) {
        *self.inner.trash.lock().unwrap() = Arc::new(f);
    }

    /// Ersetzt die Schnittstellen-Aufloesung (fuer Tests).
    pub fn set_resolver(&self, f: impl Fn(&str) -> Option<IpAddr> + Send + Sync + 'static) {
        *self.inner.resolver.lock().unwrap() = Arc::new(f);
    }

    /// Leitet Anfragen an einen Hoster auf einen Testserver um (nur Tests).
    pub fn override_hoster(&self, real: &str, to: &str) {
        self.inner.hoster_overrides.lock().unwrap().push((real.into(), to.into()));
    }

    /// Hoster-Aufloesung ueber den aktuellen Engine-Client (gleiche Schnittstellen-Bindung).
    fn hosters(&self) -> velo_hosters::Hosters {
        let mut h = velo_hosters::Hosters::new(self.inner.engine.client())
            .with_pixeldrain_auth(self.inner.pixeldrain_auth.lock().unwrap().clone());
        for (a, b) in self.inner.hoster_overrides.lock().unwrap().iter() {
            h = h.with_override(a, b);
        }
        h
    }

    pub fn set_pixeldrain_key(&self, key: Option<&str>) -> Result<()> {
        let auth = key.map(velo_hosters::pixeldrain_token).transpose()
            .map_err(|e| Error::Hoster(e.to_string()))?;
        *self.inner.pixeldrain_auth.lock().unwrap() = auth;
        Ok(())
    }

    pub fn has_pixeldrain_key(&self) -> bool {
        self.inner.pixeldrain_auth.lock().unwrap().is_some()
    }

    pub async fn verify_pixeldrain_key(&self, key: &str) -> Result<()> {
        let auth = velo_hosters::pixeldrain_token(key).map_err(|e| Error::Hoster(e.to_string()))?;
        let line = self.line();
        self.net_guard()?;
        self.on_line(&line, self.hosters().verify_pixeldrain_key(auth)).await?.map_err(|e| Error::Hoster(e.to_string()))
    }

    fn download_headers(&self, url: &str, headers: &[(String, String)]) -> velo_engine::header::HeaderMap {
        let mut headers = header_map(headers);
        if let Some(auth) = self.hosters().pixeldrain_download_auth(url) {
            headers.insert(velo_engine::header::AUTHORIZATION, auth);
        }
        headers
    }

    /// Link -> echte Datei. Bekannte Hoster ueber ihre Schnittstelle, jede andere Webseite
    /// ueber den allgemeinen Aufloeser. Antwortet der Server gleich mit einer Datei, bleibt der Link.
    /// `fresh`: gemerkte Aufloesung verbrauchen (Start), sonst nur ansehen.
    async fn locate(&self, url: &str, headers: &[(String, String)], fresh: bool) -> Result<Located> {
        if velo_links::classify(url) == velo_links::Kind::Magnet {
            return Err(Error::Hoster("Magnet-Links kann Velo noch nicht laden.".into()));
        }
        if velo_hosters::supports(url) {
            return self.locate_known(url, headers).await;
        }
        if let Some(l) = self.remembered(url, fresh) {
            return Ok(l);
        }
        let first = self.inner.engine.probe(url, &self.download_headers(url, headers)).await;
        if !maybe_page(&first) {
            return Ok(Located { headers: headers.to_vec(), filename: None, info: first? });
        }
        use velo_hosters::generic::Found;
        match self.discover(url, headers).await {
            Ok(Found::File(f)) => {
                let l = self.confirm(f).await?;
                self.remember(url, &l);
                Ok(l)
            }
            Ok(Found::Files(f)) => Err(many_files(f.len())),
            Ok(Found::Browser { captcha, .. }) => Err(Error::Browser { captcha }),
            Ok(Found::Page) => {
                let info = first?;
                // Nur ausdrueckliche .htm(l)-Adressen als Webseite speichern, sonst kaeme Muell heraus
                if is_html_url(url) {
                    Ok(Located { headers: headers.to_vec(), filename: None, info })
                } else {
                    Err(Error::Browser { captcha: false })
                }
            }
            Err(e) => {
                first?;
                Err(hoster_error(e))
            }
        }
    }

    async fn locate_known(&self, url: &str, headers: &[(String, String)]) -> Result<Located> {
        let mut files = self.hosters().resolve(url).await.map_err(hoster_error)?;
        if files.len() != 1 {
            return Err(many_files(files.len()));
        }
        let f = files.remove(0);
        let mut h = headers.to_vec();
        h.extend(f.headers);
        let info = self.inner.engine.probe(&f.url, &self.download_headers(&f.url, &h)).await?;
        // Fehlerseite statt Datei. Echte Webseiten nur, wenn die Datei so heisst
        if is_html(&info) && !f.filename.as_deref().is_some_and(is_html_url) && !is_html_url(&f.url) {
            return Err(Error::Hoster("Der Hoster liefert eine Webseite statt der Datei.".into()));
        }
        Ok(Located { headers: h, filename: f.filename, info })
    }

    async fn discover(
        &self,
        url: &str,
        headers: &[(String, String)],
    ) -> velo_hosters::Result<velo_hosters::generic::Found> {
        let client = self.inner.engine.page_client().map_err(|e| velo_hosters::Error::Network(e.to_string()))?;
        let opts = velo_hosters::generic::Options {
            hoster: velo_links::classify(url) == velo_links::Kind::Hoster,
            ..Default::default()
        };
        velo_hosters::generic::discover(&client, url, headers, opts).await
    }

    /// Gefundene Adresse so abfragen, wie die Engine sie spaeter laedt.
    async fn confirm(&self, f: velo_hosters::Resolved) -> Result<Located> {
        let info = self.inner.engine.probe(&f.url, &header_map(&f.headers)).await?;
        if is_html(&info) {
            return Err(Error::Browser { captcha: false });
        }
        // Server leitet noch einmal um: Cookies nur an den Server, fuer den sie gedacht sind
        let host = |u: &str| velo_engine::reqwest::Url::parse(u).ok().and_then(|u| u.host_str().map(str::to_string));
        let mut headers = f.headers;
        if host(&info.final_url) != host(&f.url) {
            headers.retain(|(k, _)| !k.eq_ignore_ascii_case("cookie"));
        }
        Ok(Located { headers, filename: f.filename, info })
    }

    fn remember(&self, url: &str, l: &Located) {
        let mut map = self.inner.located.lock().unwrap();
        map.retain(|_, (at, _)| at.elapsed() < LOCATED_TTL);
        map.insert(url.to_string(), (Instant::now(), l.clone()));
    }

    fn remembered(&self, url: &str, take: bool) -> Option<Located> {
        let mut map = self.inner.located.lock().unwrap();
        map.retain(|_, (at, _)| at.elapsed() < LOCATED_TTL);
        if take { map.remove(url) } else { map.get(url).cloned() }.map(|(_, l)| l)
    }

    pub fn net_status(&self) -> NetStatus {
        self.inner.net.lock().unwrap().clone()
    }

    /// Speichert neue Einstellungen und wendet sie an.
    pub async fn set_settings(&self, s: Settings) -> Result<()> {
        let json = serde_json::to_string(&s).expect("Settings sind serialisierbar");
        self.inner.store.lock().unwrap().set_kv(SETTINGS_KEY, &json)?;
        *self.inner.settings.lock().unwrap() = s;
        self.apply_limit();
        self.check_network().await;
        self.shrink(self.parallel_limit()).await;
        Ok(())
    }

    /// Haelt die zuletzt gestarteten Downloads an, bis hoechstens `limit` laufen. Sie warten
    /// dann wieder; die aelteren sind weiter und laden zu Ende.
    async fn shrink(&self, limit: usize) {
        let runs = {
            let mut starting = self.inner.starting.lock().unwrap();
            let mut running = self.inner.running.lock().unwrap();
            let mut all: Vec<(u64, i64)> = starting.iter().map(|(&id, (n, _))| (*n, id)).collect();
            all.extend(running.iter().map(|(&id, r)| (r.serial, id)));
            all.sort_unstable();
            let mut runs = Vec::new();
            for (_, id) in all.into_iter().skip(limit) {
                if let Some((_, h)) = starting.remove(&id) {
                    h.abort();
                }
                runs.extend(self.take_off(&mut running, id));
            }
            runs
        };
        self.requeue(runs, None).await;
        // Auch was anderswo gerade anhaelt, belegt noch seinen Platz
        while !self.inner.halting.lock().unwrap().is_empty() && self.active().len() > limit {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Bindet die Engine an die gewaehlte Schnittstelle. Liefert den neuen Status und ob
    /// laufende Downloads neu starten muessen (Schnittstelle weg oder Adresse geaendert).
    fn apply_network(&self) -> (NetStatus, bool) {
        // Einstellung und Adresse erst hier lesen: Eine langsame Pruefung hoebe sonst mit ihrem
        // alten Stand die neue Bindung wieder auf
        let _turn = self.inner.rebind.lock().unwrap();
        let iface = self.settings().interface;
        let resolver = self.inner.resolver.lock().unwrap().clone();
        let ip = iface.as_deref().and_then(|n| resolver(n));
        let blocked = iface.is_some() && ip.is_none();
        let eng = &self.inner.engine;
        let mut restart = blocked;
        if blocked {
            // Auch der Client selbst: Ohne `net_guard` kaeme sonst noch etwas hinaus
            let _ = eng.block();
        } else if eng.bind() != ip {
            match eng.set_bind(ip) {
                Ok(()) => restart = true,
                Err(_) => {
                    // Client nicht baubar: sicherheitshalber sperren
                    let st = NetStatus { interface: iface, ip: None, blocked: true };
                    *self.inner.net.lock().unwrap() = st.clone();
                    return (st, true);
                }
            }
        }
        let st = NetStatus { interface: iface, ip, blocked };
        *self.inner.net.lock().unwrap() = st.clone();
        (st, restart)
    }

    /// Prueft die Schnittstelle (laeuft jede Sekunde). Kill-Switch: fehlt sie, werden alle
    /// laufenden Downloads sofort gestoppt und warten. Kommt sie wieder, geht es weiter.
    pub async fn check_network(&self) -> NetStatus {
        let (st, restart) = self.apply_network();
        if restart {
            let msg = st
                .blocked
                .then(|| format!("Wartet auf Netzwerkschnittstelle „{}“", st.interface.as_deref().unwrap_or("")));
            for (_, (_, h)) in self.inner.starting.lock().unwrap().drain() {
                h.abort();
            }
            let runs = {
                let mut running = self.inner.running.lock().unwrap();
                let ids: Vec<i64> = running.keys().copied().collect();
                ids.into_iter().filter_map(|id| self.take_off(&mut running, id)).collect()
            };
            self.requeue(runs, msg.as_deref()).await;
        }
        self.launch(unix_seconds());
        st
    }

    /// Fehler, solange die gewaehlte Schnittstelle fehlt oder Velo noch nicht an ihre Adresse
    /// gebunden ist. Sieht jedes Mal frisch nach, damit zwischen Wegfall und naechster Pruefung
    /// (bis zu 1 s) nichts mehr hinausgeht.
    pub fn net_guard(&self) -> Result<()> {
        let Some(name) = self.settings().interface else { return Ok(()) };
        let resolver = self.inner.resolver.lock().unwrap().clone();
        let ip = resolver(&name);
        if self.inner.net.lock().unwrap().blocked || ip.is_none() || self.inner.engine.bind() != ip {
            return Err(Error::Network(format!(
                "Netzwerkschnittstelle „{name}“ ist nicht verbunden. Downloads sind gesperrt."
            )));
        }
        Ok(())
    }

    /// Stoppt Downloads mit Checkpoint und reiht sie wieder ein.
    async fn requeue(&self, runs: Vec<(Running, Busy)>, msg: Option<&str>) {
        for (run, _) in &runs {
            run.dl.cancel(); // erst alle stoppen, dann sichern
        }
        for (run, busy) in runs {
            let _ = self.settle(busy.id, run.dl, Some(State::Queued), msg).await;
        }
    }

    /// Nur aufrufen, solange `starting` oder `running` gesperrt ist.
    fn busy(&self, id: i64) -> Busy {
        self.inner.busy.lock().unwrap().insert(id, None);
        Busy { inner: self.inner.clone(), id }
    }

    /// Nimmt einen laufenden Download heraus. Sein Platz wird erst nach `settle` frei.
    fn take_off(&self, running: &mut HashMap<i64, Running>, id: i64) -> Option<(Running, Busy)> {
        let run = running.remove(&id)?;
        self.inner.halting.lock().unwrap().insert(id);
        Some((run, self.busy(id)))
    }

    /// Was gerade startet, laedt oder noch anhaelt: So viele Plaetze sind belegt.
    fn active(&self) -> HashSet<i64> {
        self.active_with(&self.inner.starting.lock().unwrap())
    }

    fn active_with(&self, starting: &HashMap<i64, (u64, tokio::task::AbortHandle)>) -> HashSet<i64> {
        let running = self.inner.running.lock().unwrap();
        let halting = self.inner.halting.lock().unwrap();
        starting.keys().chain(running.keys()).chain(halting.iter()).copied().collect()
    }

    /// Haelt einen Download an und sichert seinen Stand. Wird er dabei noch fertig, ist er
    /// fertig, sonst geht es mit `next` weiter (`None`: Zustand bleibt, wie er ist).
    /// Danach ist sein Platz frei.
    async fn settle(&self, id: i64, dl: Download, next: Option<State>, msg: Option<&str>) -> Result<()> {
        let saved = self.halt_and_save(id, dl, next, msg).await;
        self.inner.halting.lock().unwrap().remove(&id);
        saved
    }

    async fn halt_and_save(&self, id: i64, dl: Download, next: Option<State>, msg: Option<&str>) -> Result<()> {
        let (dl, result) = halt(dl).await;
        let p = dl.progress_with(false);
        if result.is_ok() {
            let end = End { loaded: Loaded::Missing(vec![], p.done), ..End::new(id, State::Done, None) };
            let saved = self.save_end(&mut self.inner.store.lock().unwrap(), end);
            self.inner.ended.lock().unwrap().push(Tick {
                id,
                state: State::Done,
                done: p.done,
                total: p.total,
                speed: 0.0,
                connections: 0,
                segments: None,
                error: None,
            });
            return saved;
        }
        let mut synced = Ok(());
        let loaded = match dl.checkpoint_parts() {
            // Was die Platte nicht bestaetigt hat, gilt nicht als geladen
            _ if unsynced(&result) => Loaded::Keep,
            Some((rem, _, file)) => {
                let fault = self.inner.engine.faults().check(Step::Sync);
                let sync = tokio::task::spawn_blocking(move || fault.and_then(|()| file.sync_data())).await;
                synced = sync.unwrap_or_else(|e| Err(std::io::Error::other(e)));
                if synced.is_ok() { Loaded::Missing(rem, p.done) } else { Loaded::Keep }
            }
            None if all_loaded(&p) => Loaded::Missing(vec![], p.done),
            None => Loaded::Nothing,
        };
        let end = End { id, loaded, state: next.map(|s| (s, msg.map(Into::into))), retry_at: None };
        self.save_end(&mut self.inner.store.lock().unwrap(), end)?;
        Ok(synced?)
    }

    pub fn engine(&self) -> &Engine {
        &self.inner.engine
    }

    pub fn settings(&self) -> Settings {
        self.inner.settings.lock().unwrap().clone()
    }

    fn apply_limit(&self) {
        let (limiter, bps) = (self.inner.engine.global_limiter(), self.settings().limit_bps);
        if limiter.rate() != bps {
            limiter.set_rate(bps);
        }
    }

    pub fn list(&self) -> Result<Vec<Item>> {
        Ok(self.inner.store.lock().unwrap().list()?.iter().map(Item::from).collect())
    }

    pub fn get(&self, id: i64) -> Result<Item> {
        Ok(Item::from(&self.inner.store.lock().unwrap().get(id)?))
    }

    /// Prueft einen Link online: Datei oder Webseite? Groesse, Name, Fortsetzbarkeit.
    /// Haelt sich an die Schnittstellen-Bindung (Kill-Switch).
    pub async fn check_link(&self, url: &str) -> LinkCheck {
        self.on_any_line(|| self.check_link_once(url)).await
    }

    async fn check_link_once(&self, url: &str) -> LinkCheck {
        use velo_links::Kind;
        let kind = velo_links::classify(url);
        let mut c = LinkCheck {
            url: url.to_string(),
            kind,
            status: LinkStatus::Unsupported,
            size: None,
            filename: None,
            content_type: None,
            resumable: false,
            message: None,
            children: vec![],
            retry_at: None,
            optional: false,
        };
        if velo_hosters::supports(url) {
            c.kind = Kind::Hoster;
            if let Err(e) = self.net_guard() {
                c.status = LinkStatus::Offline;
                c.message = Some(e.to_string());
                return c;
            }
            match self.hosters().resolve(url).await {
                Ok(files) if files.len() == 1 => {
                    let f = &files[0];
                    match self.inner.engine.probe(&f.url, &self.download_headers(&f.url, &f.headers)).await {
                        Ok(info) if !info.content_type.as_deref().is_some_and(|t| t.starts_with("text/html")) => {
                            c.status = LinkStatus::Online;
                            c.size = f.size.or(info.size);
                            c.resumable = info.ranges;
                            c.filename = f.filename.clone().or(Some(info.filename));
                            c.content_type = info.content_type;
                        }
                        Ok(_) => {
                            c.status = LinkStatus::Offline;
                            c.message = Some("Hoster liefert eine Webseite statt der Datei".into());
                        }
                        Err(e) => {
                            c.status = LinkStatus::Offline;
                            c.message = Some(e.to_string());
                        }
                    }
                }
                Ok(files) => {
                    c.status = if files.is_empty() { LinkStatus::Offline } else { LinkStatus::Online };
                    c.size = files.iter().map(|f| f.size).sum::<Option<u64>>();
                    c.filename = files.first().and_then(|f| f.package.clone());
                    c.message = Some(format!("{} Dateien", files.len()));
                    c.children = files;
                }
                Err(e) => c.failed(e),
            }
            return c;
        }
        let stream = kind == Kind::Video && velo_engine::reqwest::Url::parse(url).is_ok_and(|u| velo_links::is_stream(u.path()));
        if stream || kind == Kind::Magnet {
            c.message = Some(if stream { "Video-Modul folgt" } else { "Torrent-Modul folgt" }.into());
            return c;
        }
        if let Err(e) = self.net_guard() {
            c.status = LinkStatus::Offline;
            c.message = Some(e.to_string());
            return c;
        }
        let first = self.inner.engine.probe(url, &Default::default()).await;
        if let Ok(info) = &first
            && !is_html(info)
        {
            c.kind = if kind == Kind::Torrent { Kind::Torrent } else { Kind::Direct };
            c.fill(info, None);
            return c;
        }
        if let Err(e) = &first
            && !maybe_page(&first)
        {
            c.status = if e.is_throttle() { LinkStatus::Limited } else { LinkStatus::Offline };
            c.message = Some(e.to_string());
            return c;
        }
        // Webseite: selbst nach dem Download suchen
        use velo_hosters::generic::Found;
        match self.discover(url, &[]).await {
            Ok(Found::File(f)) => match self.confirm(f).await {
                Ok(l) => {
                    self.remember(url, &l);
                    c.kind = Kind::Hoster;
                    c.fill(&l.info, l.filename.clone());
                }
                Err(Error::Browser { captcha }) => c.via_browser(captcha, None),
                Err(e) => {
                    c.status = LinkStatus::Offline;
                    c.message = Some(e.to_string());
                }
            },
            Ok(Found::Files(files)) => {
                c.kind = Kind::Hoster;
                c.status = LinkStatus::Online;
                c.size = files.iter().map(|f| f.size).sum::<Option<u64>>();
                c.message = Some(format!("{} Dateien", files.len()));
                c.children = files;
                c.optional = true;
            }
            Ok(Found::Browser { filename, captcha }) => c.via_browser(captcha, filename),
            Ok(Found::Page) => match first {
                // HTML ist nie die gesuchte Datei (auch nicht unter ".../x.rar": Fehlerseite)
                Ok(info) => c.page(&info),
                Err(e) => {
                    c.status = LinkStatus::Offline;
                    c.message = Some(e.to_string());
                }
            },
            Err(e) => c.failed(e),
        }
        c
    }

    /// Neuen Download anlegen: Server abfragen, Zielpfad festlegen, ggf. starten.
    pub async fn add(&self, url: &str, opts: AddOptions) -> Result<Item> {
        Ok(self.add_with(url, opts, false, true).await?.0)
    }

    /// Wie `add`, laedt aber nichts doppelt: Fertige Dateien werden uebersprungen, angefangene
    /// fortgesetzt. Erkannt an der Adresse oder an Name und genauer Groesse. Ob etwas Fertiges
    /// noch dieselbe Datei ist, entscheidet die Antwort des Servers.
    pub async fn add_or_reuse(&self, url: &str, opts: AddOptions) -> Result<(Item, Added)> {
        if opts.scheduled_at.is_none()
            && !opts.replace
            && let Some(row) = self.find_known(|r| r.url == url)?
            && row.state != State::Done
            && (row.state != State::Failed || opts.headers.is_empty())
        {
            return self.reuse(row, url, &opts);
        }
        self.add_with(url, opts, true, true).await
    }

    /// Eintrag fuer dieselbe Datei. Fertige zaehlen nur, wenn die Datei noch vollstaendig da ist.
    fn find_known(&self, same: impl Fn(&DownloadRow) -> bool) -> Result<Option<DownloadRow>> {
        let rows = self.inner.store.lock().unwrap().list()?;
        Ok(rows.into_iter().find(|r| {
            same(r)
                && (r.state != State::Done
                    || file_len(&r.path) == Some(r.info.size.unwrap_or(r.done_bytes)))
        }))
    }

    fn reuse(&self, row: DownloadRow, url: &str, opts: &AddOptions) -> Result<(Item, Added)> {
        if row.state == State::Done {
            // Fuer "Trotzdem neu laden": der alte Link ist vielleicht abgelaufen
            self.offer(row.id, url, &opts.headers)?;
        }
        if !opts.start || !matches!(row.state, State::Paused | State::Failed) {
            return Ok((self.get(row.id)?, Added::Already));
        }
        self.wake(&row);
        {
            let st = self.inner.store.lock().unwrap();
            if row.url != url || !opts.headers.is_empty() {
                st.set_source(row.id, url, &opts.headers)?;
            }
            st.set_state(row.id, State::Queued, None)?;
        }
        self.launch(unix_seconds());
        Ok((self.get(row.id)?, Added::Resumed))
    }

    /// Merkt sich zu einer fertigen Datei die neue Quelle, Cookies nur im Speicher.
    fn offer(&self, id: i64, url: &str, headers: &[(String, String)]) -> Result<()> {
        self.inner.store.lock().unwrap().set_source(id, url, &[])?;
        self.inner.offered.lock().unwrap().insert(id, headers.to_vec());
        Ok(())
    }

    /// Ohne `ask` steht der Eintrag sofort in der Liste, und erst sein Start fragt den Server.
    async fn add_with(&self, url: &str, opts: AddOptions, reuse: bool, ask: bool) -> Result<(Item, Added)> {
        let reuse = reuse && !opts.replace;
        validate_schedule(opts.scheduled_at, "Starttermin")?;
        if opts.scheduled_at.is_some() {
            let parsed = velo_engine::reqwest::Url::parse(url)
                .map_err(|_| Error::Schedule("Der geplante Download benötigt eine gültige Adresse.".into()))?;
            if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
                return Err(Error::Schedule("Geplante Downloads benötigen einen HTTP- oder HTTPS-Link.".into()));
            }
        } else if ask {
            self.net_guard()?;
        }
        // Hoster: echte Adresse holen; gespeichert wird die Hoster-Seite (Direktlinks laufen ab)
        let mut retry_at = opts.retry_at.filter(|at| *at > unix_seconds() && velo_hosters::supports(url));
        let mut crowded = None;
        let mut hoster_name = None;
        let mut headers = None;
        let mut info = None;
        if ask && retry_at.is_none() && opts.scheduled_at.is_none() {
            let look = || async {
                self.net_guard()?;
                self.locate(url, &opts.headers, false).await
            };
            match self.on_any_line(look).await {
                Ok(l) => {
                    hoster_name = l.filename;
                    headers = Some(l.headers);
                    info = Some(l.info);
                }
                Err(Error::HosterWait(seconds)) => retry_at = Some(retry_deadline(seconds)),
                Err(e) if let Some(seconds) = e.crowded() => {
                    crowded = Some(e);
                    retry_at = Some(retry_deadline(seconds));
                }
                Err(e) => return Err(e),
            }
        }
        // Ein Limit sagt nichts gegen die vorhandene Datei: nicht noch einmal anstellen
        if reuse
            && retry_at.is_some()
            && let Some(row) = self.find_known(|r| r.url == url && r.state == State::Done)?
        {
            return self.reuse(row, url, &opts);
        }
        let unseen = reuse && info.is_none() && opts.scheduled_at.is_none();
        let info = info.unwrap_or_else(|| ProbeInfo {
            final_url: String::new(),
            filename: opts.filename.clone().unwrap_or_default(),
            size: None,
            ranges: false,
            etag: None,
            last_modified: None,
            content_type: None,
        });
        let s = self.settings();
        let dir = opts.dir.clone().unwrap_or(s.download_dir);
        let clean = if opts.exact_name { velo_engine::filename::windows_name } else { velo_engine::filename::sanitize };
        let name = opts
            .filename
            .clone()
            .or(hoster_name)
            .map(|n| clean(&n))
            .filter(|n| !n.is_empty())
            .or_else(|| (!info.filename.is_empty()).then(|| info.filename.clone()))
            .or_else(|| velo_engine::filename::from_url(url))
            .unwrap_or_else(|| "Hoster-Download".into());
        let mut done = None;
        if reuse {
            let size = info.size.filter(|s| *s > 0);
            if let Some(row) = self.find_known(|r| is_same(r, url, &name, &info))? {
                // Wartet der Eintrag auf einen frischen Link, muss auch der Inhalt passen. Sonst
                // wird es ein eigener Download, und der alte Stand bleibt.
                let l = Located { headers: headers.unwrap_or_default(), filename: None, info: info.clone() };
                match if refresh::needs_link(&row) { self.fits(&row, &l).await } else { Ok(()) } {
                    Ok(()) => return self.reuse(row, url, &opts),
                    Err(e) if e.is_other_file() => {}
                    Err(e) => return Err(e),
                }
            }
            // Frueher geladen und nur aus der Liste entfernt
            if let Some(size) = size {
                done = self.finished_before(&dir, &name, size, &info)?.map(|p| (p, size));
            }
            // Fertig, aber die Datei ist weg: denselben Eintrag neu laden statt eines zweiten am selben Ort
            if done.is_none() && opts.start && opts.scheduled_at.is_none() && retry_at.is_none() {
                let key = path_key(&dir.join(&name));
                let rows = self.inner.store.lock().unwrap().list()?;
                let old = rows.into_iter().find(|r| r.state == State::Done && r.url == url && path_key(&r.path) == key);
                if let Some(row) = old
                    && self.is_gone(&row)
                {
                    self.restart(&[row.id], false, |st, id| st.set_source(id, url, &opts.headers)).await?;
                    self.launch(unix_seconds());
                    return Ok((self.get(row.id)?, Added::New));
                }
            }
        }
        if let Some((path, size)) = done {
            let mut st = self.inner.store.lock().unwrap();
            let id = st.insert(&NewDownload {
                url,
                path: &path,
                info: &info,
                state: State::Paused,
                connections: s.connections,
                limit_bps: 0,
                category: opts.category.as_deref(),
                headers: &[],
                retry_at: None,
                scheduled_at: None,
            })?;
            st.save_checkpoint(id, &[], size)?;
            st.set_state(id, State::Done, None)?;
            drop(st);
            self.offer(id, url, &opts.headers)?;
            return Ok((self.get(id)?, Added::Already));
        }
        std::fs::create_dir_all(&dir)?;
        let exact = dir.join(&name);
        let mut replace = opts.replace && std::fs::symlink_metadata(&exact).is_ok_and(|m| m.is_file());
        if opts.replace {
            let key = path_key(&exact);
            let rows = self.inner.store.lock().unwrap().list()?;
            // Von mehreren Eintraegen an diesem Ort: der unfertige, sonst der, dessen Datei dort liegt
            let here = rows.into_iter().filter(|r| path_key(&r.path) == key && (replace || r.state != State::Done));
            let row = here.max_by_key(|r| (r.state != State::Done, r.finished_at));
            let same_file = |r: &DownloadRow| {
                info.size.is_some_and(|s| s > 0 && r.info.size == Some(s))
                    && same_version(&r.info.etag, &r.info.last_modified, &info) != Some(false)
            };
            match row {
                // Angefangenes nur behalten, wenn es dieselbe Datei sein kann. Das prueft der Start.
                Some(row)
                    if row.state == State::Done
                        || row.done_bytes > 0 && row.info.size.zip(info.size).is_some_and(|(a, b)| a != b) =>
                {
                    let info = ProbeInfo { filename: name, ..info };
                    self.restart(&[row.id], true, |st, id| {
                        st.set_source(id, url, &opts.headers)?;
                        st.set_info(id, &info)?;
                        st.clear_checkpoint(id)?;
                        retry_at.map_or(Ok(()), |at| st.defer(id, at))?;
                        opts.scheduled_at.map_or(Ok(()), |at| st.schedule(id, Some(at)))
                    })
                    .await?;
                    self.launch(unix_seconds());
                    return Ok((self.get(row.id)?, Added::New));
                }
                Some(row) if row.done_bytes > 0 || row.url == url || same_file(&row) => return self.reuse(row, url, &opts),
                // Fuer diesen Namen steht schon eine andere Datei an, noch ohne Daten: diese hier daneben
                Some(_) => replace = false,
                None => {}
            }
        }
        let path = if replace { exact } else { self.reserve(&dir, &name)? };
        self.inner.engine.faults().check(Step::Reserved)?;
        let new = NewDownload {
            url,
            path: &path,
            info: &info,
            state: if opts.start { State::Queued } else { State::Paused },
            connections: opts.connections.unwrap_or(s.connections),
            limit_bps: 0,
            category: opts.category.as_deref(),
            headers: &opts.headers,
            // Ohne Start gilt die kurze Wartezeit nicht: Bis der Nutzer startet, ist sie vorbei
            retry_at: retry_at.filter(|_| opts.start || crowded.is_none()),
            scheduled_at: opts.scheduled_at,
        };
        let saved = {
            let st = self.inner.store.lock().unwrap();
            st.batch(|st| {
                st.delete_kv(&finished_key(&path))?;
                tidy::done(st, &path)?;
                let id = st.insert(&new)?;
                if unseen {
                    st.set_kv(&unseen_key(id), "1")?;
                }
                if crowded.is_some() && opts.start {
                    st.set_state(id, State::Queued, Some(BUSY))?;
                }
                Ok::<_, velo_store::Error>(id)
            })
        };
        let id = match saved {
            Ok(id) => id,
            Err(e) => {
                // Nur den eigenen Platzhalter, nie die Datei, die ersetzt werden soll
                if file_len(&path) == Some(0) {
                    let _ = std::fs::remove_file(&path);
                    let _ = tidy::done(&self.inner.store.lock().unwrap(), &path);
                }
                return Err(e.into());
            }
        };
        if opts.start {
            if let Some(e) = &crowded {
                self.note_crowd(id, url, e);
            }
            self.launch(unix_seconds());
        }
        Ok((self.get(id)?, Added::New))
    }

    /// Diese Datei, frueher geladen und nur aus der Liste entfernt
    fn finished_before(&self, dir: &Path, name: &str, size: u64, info: &ProbeInfo) -> Result<Option<PathBuf>> {
        let is_it = |path: &Path, known: &str| is_finished(known, size, info) && file_len(path) == Some(size);
        let path = dir.join(name);
        let known = self.inner.store.lock().unwrap().get_kv(&finished_key(&path))?;
        Ok(match known {
            Some(known) if is_it(&path, &known) => Some(path),
            _ => self.disguised(dir, name)?.into_iter().find(|(p, known)| is_it(p, known)).map(|(p, _)| p),
        })
    }

    /// Holt nach, was `add_or_reuse` ohne Antwort des Servers nicht pruefen konnte: Gibt es die
    /// Datei schon, haelt der Eintrag einmal an, statt sie von selbst doppelt zu laden. Was selbst
    /// angehalten oder gescheitert ist, zaehlt nicht: Sonst laedt am Ende keiner.
    fn check_unseen(&self, row: &DownloadRow, l: &Located) -> Result<()> {
        let key = unseen_key(row.id);
        if self.inner.store.lock().unwrap().get_kv(&key)?.is_none() {
            return Ok(());
        }
        let known = Some(&row.info.filename).filter(|n| !n.is_empty()).or(l.filename.as_ref()).unwrap_or(&l.info.filename);
        let name = velo_engine::filename::sanitize(known);
        let mut there = self
            .find_known(|r| r.id != row.id && !matches!(r.state, State::Paused | State::Failed) && is_same(r, &row.url, &name, &l.info))?
            .is_some();
        if let (false, Some(size), Some(dir)) = (there, l.info.size.filter(|s| *s > 0), row.path.parent()) {
            there = self.finished_before(dir, &name, size, &l.info)?.is_some();
        }
        self.inner.store.lock().unwrap().delete_kv(&key)?;
        if there { Err(Error::There) } else { Ok(()) }
    }

    /// Aus der Liste entfernte Dateien, die ohne ihre tarnenden Zeichen `name` hiessen, mit Vermerk.
    /// Bis 0.5.3 blieben solche Zeichen im Namen.
    fn disguised(&self, dir: &Path, name: &str) -> Result<Vec<(PathBuf, String)>> {
        let prefix = finished_key(&dir.join(""));
        let known = self.inner.store.lock().unwrap().kv_prefix(&prefix)?;
        let name = name.to_lowercase();
        let hits = known.into_iter().filter_map(|(key, value)| {
            let old = &key[prefix.len()..];
            let same = !old.contains(['/', '\\']) && old != name && velo_engine::filename::sanitize(old) == name;
            // Der Vermerk ist klein geschrieben
            same.then(|| (real_case(dir.join(old)), value))
        });
        Ok(hits.collect())
    }

    /// Belegt einen freien Namen mit einer leeren Datei. Das gelingt nur, wenn es sie noch nicht
    /// gibt; so bekommen auch gleichzeitige Downloads nie denselben Namen.
    fn reserve(&self, dir: &Path, name: &str) -> Result<PathBuf> {
        // Namen unfertiger Eintraege bleiben belegt, auch wenn ihr Platzhalter verschwunden ist
        let open: HashSet<String> = {
            let st = self.inner.store.lock().unwrap();
            let mut open = relocate::journal_targets(&st)?;
            open.extend(st.paths()?.iter().filter(|(_, s)| *s != State::Done).map(|(p, _)| path_key(p)));
            open
        };
        let there = |p: &Path| std::fs::symlink_metadata(p).is_ok();
        for p in names(dir, name).filter(|p| !open.contains(&path_key(p)) && !there(p)) {
            // Erst vermerken: Nach einem Absturz gehoerte die leere Datei sonst niemandem
            tidy::note(&self.inner.store.lock().unwrap(), &p, Rest::Name)?;
            let Err(e) = std::fs::OpenOptions::new().write(true).create_new(true).open(&p) else { return Ok(p) };
            // War jemand schneller, gehoert der Vermerk vielleicht schon ihm
            if !there(&p) {
                tidy::done(&self.inner.store.lock().unwrap(), &p)?;
                return Err(e.into());
            }
        }
        unreachable!("die Namen gehen nie aus")
    }

    /// Plant einen wartenden Download neu oder entfernt seinen Termin.
    pub async fn schedule(&self, id: i64, scheduled_at: Option<i64>) -> Result<()> {
        {
            let _queue = self.inner.queue.lock().await;
            validate_schedule(scheduled_at, "Starttermin")?;
            let mut starting = self.inner.starting.lock().unwrap();
            let store = self.inner.store.lock().unwrap();
            let row = store.get(id)?;
            if matches!(row.state, State::Running | State::Done) {
                return Err(Error::Schedule("Der Download läuft bereits oder ist abgeschlossen.".into()));
            }
            validate_schedule_order(scheduled_at, row.pause_at)?;
            // Der Termin des Nutzers ersetzt die Wartezeit, solange der Server nur ausgelastet war
            if scheduled_at.is_some() {
                skip_busy(&store, &row)?;
                self.wake(&row);
            }
            store.schedule(id, scheduled_at)?;
            if let Some((_, h)) = starting.remove(&id) {
                h.abort();
            }
        }
        self.launch(unix_seconds());
        Ok(())
    }

    pub async fn schedule_pause(&self, id: i64, pause_at: Option<i64>) -> Result<()> {
        let _queue = self.inner.queue.lock().await;
        validate_schedule(pause_at, "Pausentermin")?;
        let store = self.inner.store.lock().unwrap();
        let row = store.get(id)?;
        if !matches!(row.state, State::Queued | State::Running) {
            return Err(Error::Schedule("Pausentermine sind für wartende und laufende Downloads verfügbar.".into()));
        }
        validate_schedule_order(row.scheduled_at, pause_at)?;
        store.schedule_pause(id, pause_at)?;
        Ok(())
    }

    /// Pausiert: Abbruch, letzter Checkpoint, Status `paused`.
    pub async fn pause(&self, id: i64) -> Result<()> {
        {
            let _queue = self.inner.queue.lock().await;
            self.pause_row(id).await?;
        }
        self.launch(unix_seconds());
        Ok(())
    }

    /// Pausiert ohne die Warteschlange erneut zu starten. Aufrufer halten das Queue-Lock.
    async fn pause_row(&self, id: i64) -> Result<()> {
        if let Some((run, _busy)) = self.stop(id).await? {
            self.settle(id, run.dl, Some(State::Paused), None).await?;
        }
        self.stop_asking(|n| n == id)
    }

    /// Nimmt einen Download aus dem Betrieb. Laeuft er noch nicht, ist er danach pausiert.
    /// Wartet, bis niemand sonst mehr an seinen Dateien arbeitet.
    async fn stop(&self, id: i64) -> Result<Option<(Running, Busy)>> {
        let mut saved = Ok(());
        loop {
            {
                let mut starting = self.inner.starting.lock().unwrap();
                if let Some((_, h)) = starting.remove(&id) {
                    h.abort();
                }
                let mut running = self.inner.running.lock().unwrap();
                if let Some(taken) = self.take_off(&mut running, id) {
                    return Ok(Some(taken));
                }
                let free = !self.inner.busy.lock().unwrap().contains_key(&id);
                let mut st = self.inner.store.lock().unwrap();
                let row = self.true_rows(&st)?.into_iter().find(|r| r.id == id).ok_or(velo_store::Error::NotFound(id))?;
                if row.state == State::Queued {
                    saved = self.save_end(&mut st, End::new(id, State::Paused, None));
                    if saved.is_ok() {
                        let _ = skip_busy(&st, &row);
                    }
                }
                // Ein Umzug geht zu Ende, danach bleibt der Eintrag pausiert
                if free || self.is_moving(id) {
                    return saved.map(|()| None);
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Startet sofort, auch aus der Warteschlange heraus. Sind alle Plaetze belegt, macht der
    /// zuletzt gestartete Download Platz und wartet; die aelteren laden weiter.
    pub async fn resume(&self, id: i64) -> Result<()> {
        let _queue = self.inner.queue.lock().await;
        let now = unix_seconds();
        self.save_late()?;
        {
            let starting = self.inner.starting.lock().unwrap();
            let st = self.inner.store.lock().unwrap();
            let row = st.get(id)?;
            if matches!(row.state, State::Done | State::Running) || starting.contains_key(&id) {
                return Ok(());
            }
            skip_busy(&st, &row)?;
            self.wake(&row);
            st.set_state(id, State::Queued, None)?;
            self.inner.no_space.lock().unwrap().remove(&id);
            // Wird der letzte Stand gerade noch gesichert, geht es gleich danach los
            self.inner.retries.lock().unwrap().remove(&id);
            // Termin oder Wartezeit des Hosters gilt weiter, ein Umzug geht vor
            if !due(&st.get(id)?, now) || self.is_moving(id) {
                return Ok(());
            }
        }
        self.net_guard()?;
        // Die Schleife ruft jede Sekunde `launch`: Der freie Platz gehoert diesem Download
        *self.inner.prefer.lock().unwrap() = Some(id);
        self.shrink(self.parallel_limit().saturating_sub(1)).await;
        self.launch(now);
        *self.inner.prefer.lock().unwrap() = None;
        Ok(())
    }

    /// Entfernt den Eintrag, optional auch die Datei.
    pub async fn remove(&self, id: i64, delete_file: bool) -> Result<()> {
        {
            let _queue = self.inner.queue.lock().await;
            self.get(id)?;
            self.settle_files(&[id]).await;
            let gone = self.drop_rows(|r| r.id == id, |_| delete_file).await?;
            self.delete_files(&gone)?;
        }
        self.launch(unix_seconds());
        Ok(())
    }

    /// Haelt die Eintraege an und entfernt sie, alle zusammen oder keinen. `delete` entscheidet mit
    /// dem letzten Stand (fertig?), ob auch die Dateien weg sollen; das erledigt danach
    /// `delete_files`. Aufrufer halten das Queue-Lock.
    async fn drop_rows(&self, wanted: impl Fn(&DownloadRow) -> bool, delete: impl Fn(bool) -> bool) -> Result<Vec<Gone>> {
        loop {
            let ids: HashSet<i64> = {
                let rows = self.true_rows(&self.inner.store.lock().unwrap())?;
                rows.iter().filter(|r| wanted(r)).map(|r| r.id).collect()
            };
            // Laesst sich ihr Stand nicht sichern, ist das hier egal: Sie verschwinden ja
            let _ = self.halt_rows(|id| ids.contains(&id)).await;
            {
                // Solange `starting` gesperrt ist, faengt keiner davon wieder an
                let starting = self.inner.starting.lock().unwrap();
                let running = self.inner.running.lock().unwrap();
                let busy = self.inner.busy.lock().unwrap();
                let at_work = |id: &i64| starting.contains_key(id) || running.contains_key(id) || busy.contains_key(id);
                if !ids.iter().any(at_work) {
                    let st = self.inner.store.lock().unwrap();
                    let gone = st.batch(|st| {
                        let rows = self.true_rows(st)?.into_iter().filter(|r| ids.contains(&r.id));
                        rows.map(|r| drop_row(st, r, &delete)).collect::<Result<Vec<_>>>()
                    })?;
                    self.forget_unsaved(&ids);
                    self.forget_moves(&ids);
                    self.inner.offered.lock().unwrap().retain(|id, _| !ids.contains(id));
                    self.inner.anew.lock().unwrap().retain(|id| !ids.contains(id));
                    self.forget_crowd(&ids);
                    self.inner.refresh.lock().unwrap().forget(|id| ids.contains(&id));
                    self.inner.ended.lock().unwrap().retain(|t| !ids.contains(&t.id));
                    self.inner.retries.lock().unwrap().retain(|id, _| !ids.contains(id));
                    return Ok(gone);
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Raeumt nach `drop_rows` auf. Was ein anderer Eintrag benutzt, bleibt liegen.
    fn delete_files(&self, gone: &[Gone]) -> Result<()> {
        self.inner.engine.faults().check(Step::Removed)?;
        let paths = self.inner.store.lock().unwrap().paths()?;
        let used: HashSet<String> = paths.iter().map(|(p, _)| path_key(p)).collect();
        let open: HashSet<String> =
            paths.iter().filter(|(_, s)| *s != State::Done).map(|(p, _)| path_key(p)).collect();
        for g in gone {
            let key = path_key(&g.path);
            if open.contains(&key) {
                continue;
            }
            let had_part = g.delete && std::fs::remove_file(velo_engine::part_path(&g.path)).is_ok();
            // Neben einer Teildatei oder vor dem ersten Byte liegt am Ziel nur die alte, fertige
            // Datei ("Neu laden"). Bei Staenden aus 0.3.2 ist es dagegen die Teildatei selbst.
            let ours = g.finished || g.started && !had_part;
            let placeholder = !g.finished && file_len(&g.path) == Some(0);
            if placeholder || g.delete && ours && !used.contains(&key) {
                let _ = std::fs::remove_file(&g.path);
            }
        }
        let st = self.inner.store.lock().unwrap();
        st.batch(|st| gone.iter().filter(|g| !g.finished).try_for_each(|g| Ok(tidy::done(st, &g.path)?)))
    }

    /// Leert die Liste: nur fertige oder alles. Fertige Dateien bleiben immer auf der Platte,
    /// angefangene nur ohne `delete_partial`. Liefert die Anzahl entfernter Eintraege.
    pub async fn clear(&self, all: bool, delete_partial: bool) -> Result<usize> {
        let gone = {
            let _queue = self.inner.queue.lock().await;
            let wanted = |r: &DownloadRow| all || r.state == State::Done;
            let ids: Vec<i64> = {
                let rows = self.true_rows(&self.inner.store.lock().unwrap())?;
                rows.iter().filter(|r| wanted(r)).map(|r| r.id).collect()
            };
            self.settle_files(&ids).await;
            // Es zaehlt der Stand beim Entfernen: Was gerade noch fertig wurde, bleibt
            let gone = self.drop_rows(wanted, |finished| delete_partial && !finished).await?;
            self.delete_files(&gone)?;
            gone
        };
        self.launch(unix_seconds());
        Ok(gone.len())
    }

    pub async fn pause_all(&self) -> Result<()> {
        let _queue = self.inner.queue.lock().await;
        self.halt_rows(|_| true).await
    }

    pub async fn pause_items(&self, ids: &[i64]) -> Result<()> {
        {
            let _queue = self.inner.queue.lock().await;
            self.halt_rows(|id| ids.contains(&id)).await?;
        }
        self.launch(unix_seconds());
        Ok(())
    }

    /// Haelt erst alles an und sichert dann, damit keiner derweil weiterlaedt oder nachrueckt.
    /// Auch bei einem Fehler steht danach alles still. Aufrufer halten das Queue-Lock.
    async fn halt_rows(&self, wanted: impl Fn(i64) -> bool) -> Result<()> {
        let mut rows = self.true_rows(&self.inner.store.lock().unwrap())?;
        rows.retain(|r| wanted(r.id) && matches!(r.state, State::Queued | State::Running));
        rows.sort_by_key(|r| r.state == State::Running);
        let mut runs = Vec::new();
        let mut result = Ok(());
        for r in rows {
            match self.stop(r.id).await {
                Ok(Some((run, busy))) => {
                    run.dl.cancel();
                    runs.push((r.id, run, busy));
                }
                Ok(None) => {}
                Err(e) => result = result.and(Err(e)),
            }
        }
        for (id, run, _busy) in runs {
            result = result.and(self.settle(id, run.dl, Some(State::Paused), None).await);
        }
        result.and(self.stop_asking(wanted))
    }

    /// Laedt Eintraege von vorn, egal in welchem Zustand. Eine fertige alte Datei bleibt liegen,
    /// bis die neue vollstaendig ist. Ein einzelner startet sofort, mehrere stellen sich an.
    pub async fn redownload_items(&self, ids: &[i64]) -> Result<()> {
        // Ohne VPN nichts verwerfen, was sich gerade nicht neu laden laesst
        self.net_guard()?;
        self.restart(ids, false, |_, _| Ok(())).await?;
        if let [id] = ids {
            return self.resume(*id).await;
        }
        self.launch(unix_seconds());
        Ok(())
    }

    /// Wie `redownload_items`, mit frischer Adresse aus dem Browser. Erst wenn dort wirklich eine
    /// Datei liegt, faellt der alte Stand weg.
    pub async fn redownload_from(&self, id: i64, url: &str, headers: &[(String, String)]) -> Result<Item> {
        self.net_guard()?;
        self.get(id)?;
        self.locate(url, headers, false).await?;
        self.restart(&[id], false, |st, id| st.set_source(id, url, headers)).await?;
        self.launch(unix_seconds());
        self.get(id)
    }

    /// Haelt die Eintraege an, verwirft ihren Stand und reiht sie neu ein. `adjust` passt sie im
    /// selben Schritt an, bevor ein Start sie sieht. Am Ziel liegt inzwischen eine fremde Datei?
    /// Die bleibt, der Eintrag bekommt einen freien Namen. Nur mit `replace` wird auch sie ersetzt.
    async fn restart(
        &self,
        ids: &[i64],
        replace: bool,
        adjust: impl Fn(&Store, i64) -> velo_store::Result<()>,
    ) -> Result<()> {
        let _queue = self.inner.queue.lock().await;
        self.not_moving(ids)?;
        self.mend_items(ids).await?;
        self.halt_rows(|id| ids.contains(&id)).await?;
        self.save_late()?;
        let mut rows = self.inner.store.lock().unwrap().list()?;
        rows.sort_by_key(|r| (r.position, r.id));
        let mut done: HashMap<String, Vec<(i64, Option<i64>)>> = HashMap::new();
        for r in rows.iter().filter(|r| r.state == State::Done) {
            done.entry(path_key(&r.path)).or_default().push((r.id, r.finished_at));
        }
        let (rows, others): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| ids.contains(&r.id));
        let mut open: HashSet<String> =
            others.iter().filter(|r| r.state != State::Done).map(|r| path_key(&r.path)).collect();
        for row in rows {
            let key = path_key(&row.path);
            let foreign = !replace && row.state == State::Done && {
                let later = done[&key].iter().any(|(id, at)| *id != row.id && *at >= row.finished_at);
                let known = self.inner.store.lock().unwrap().get_kv(&finished_key(&row.path))?;
                is_foreign(&row, later, known.as_deref())
            };
            // Die alte Datei ist weg und ihr Name neu vergeben: nie zu zweit in eine Teildatei schreiben
            let target = match row.path.parent() {
                Some(dir) if foreign || !open.insert(key) => Some(self.reserve(dir, &Item::from(&row).filename)?),
                _ => None,
            };
            let path = target.as_ref().unwrap_or(&row.path);
            let st = self.inner.store.lock().unwrap();
            st.delete_kv(&finished_key(path))?;
            if let Some(path) = &target {
                st.set_path_and_info(row.id, path, &row.info)?;
                tidy::done(&st, path)?;
            }
            self.inner.ended.lock().unwrap().retain(|t| t.id != row.id);
            self.inner.retries.lock().unwrap().remove(&row.id);
            self.inner.no_space.lock().unwrap().remove(&row.id);
            self.inner.refresh.lock().unwrap().forget(|id| id == row.id);
            refresh::forget_unsure(&st, row.id)?;
            st.delete_kv(&unseen_key(row.id))?;
            if row.state == State::Done || target.is_some() {
                st.reset(row.id)?;
            } else {
                // Das Geladene verfaellt erst, wenn der Server die Datei wirklich liefert
                st.requeue(row.id)?;
                self.inner.anew.lock().unwrap().insert(row.id);
            }
            if let Some(headers) = self.inner.offered.lock().unwrap().remove(&row.id) {
                st.set_source(row.id, &row.url, &headers)?;
            }
            adjust(&st, row.id)?;
        }
        Ok(())
    }

    /// Webseite, die Velo fuer einen Download selbst im Browser geoeffnet hat. Ein fertiger Direktlink von dort
    /// laeuft ab, „Neu laden“ geht deshalb wieder ueber diese Seite.
    pub fn set_page(&self, id: i64, page: &str) -> Result<()> {
        Ok(self.inner.store.lock().unwrap().set_page(id, page)?)
    }

    /// Webseite, auf der der Nutzer den Download selbst angeklickt hat. Dort koennen viele andere
    /// stehen, deshalb klickt Velo dort nie selbst, und „Neu laden“ laedt weiter direkt.
    pub fn set_click_page(&self, id: i64, page: &str) -> Result<()> {
        Ok(self.inner.store.lock().unwrap().set_click_page(id, page)?)
    }

    pub fn click_page(&self, id: i64) -> Result<Option<String>> {
        Ok(self.inner.store.lock().unwrap().click_page(id)?)
    }

    /// Seite, die „Neu laden“ im Browser oeffnen muss: die gemerkte, oder die Adresse selbst, wenn
    /// der letzte Start genau daran gescheitert ist.
    pub fn browser_page(&self, id: i64) -> Result<Option<String>> {
        let st = self.inner.store.lock().unwrap();
        if let Some(page) = st.page(id)? {
            return Ok(Some(page));
        }
        let row = st.get(id)?;
        let only_there = row.error.as_deref().is_some_and(|e| [true, false].map(browser_hint).contains(&e));
        Ok((row.state == State::Failed && only_there).then_some(row.url))
    }

    /// Groessen der Dateien, die schon an diesen Orten liegen. Ziele unfertiger Eintraege zaehlen
    /// nicht: Dort liegt nur ein Platzhalter, und derselbe Link setzt den Eintrag fort.
    pub fn existing_files(&self, paths: &[PathBuf]) -> Result<Vec<Option<u64>>> {
        let open: HashSet<String> = {
            let known = self.inner.store.lock().unwrap().paths()?;
            known.iter().filter(|(_, s)| *s != State::Done).map(|(p, _)| path_key(p)).collect()
        };
        Ok(paths.iter().map(|p| file_len(p).filter(|_| !open.contains(&path_key(p)))).collect())
    }

    /// Reiht ein, verdraengt niemanden.
    pub async fn resume_items(&self, ids: &[i64]) -> Result<()> {
        let _queue = self.inner.queue.lock().await;
        self.enqueue(|id| ids.contains(&id))
    }

    /// Schiebt die Eintraege als Block vor `before` (`None`: ans Ende). Laufendes laeuft weiter.
    pub fn reorder(&self, ids: &[i64], before: Option<i64>) -> Result<()> {
        let st = self.inner.store.lock().unwrap();
        let mut rows = st.list()?;
        rows.retain(|r| r.state != State::Done);
        rows.sort_by_key(|r| (r.state != State::Running, r.position, r.id));
        let running = rows.iter().take_while(|r| r.state == State::Running).count();
        let mut order: Vec<i64> = rows.iter().map(|r| r.id).collect();
        let queue = place(&order.split_off(running), ids, before);
        order.extend(queue);
        Ok(st.set_order(&order)?)
    }

    /// Entfernt mehrere Eintraege. Laesst sich eine Datei nicht loeschen, bleibt ihr Eintrag
    /// und der Grund wird gemeldet.
    pub async fn remove_items(&self, ids: &[i64], files: FileMode) -> Result<Removed> {
        let mut out = Removed::default();
        {
            let _queue = self.inner.queue.lock().await;
            self.settle_files(ids).await;
            // Auch ohne gesicherten Stand: Auf einer vollen Platte schafft erst das Loeschen Platz
            let _ = self.halt_rows(|id| ids.contains(&id)).await;
            let rows = self.true_rows(&self.inner.store.lock().unwrap())?;
            let mut uses: HashMap<String, usize> = HashMap::new();
            for r in &rows {
                *uses.entry(path_key(&r.path)).or_default() += 1;
            }
            let rows: Vec<DownloadRow> = rows.into_iter().filter(|r| ids.contains(&r.id)).collect();
            // Dateien zuerst: erst wenn sie weg sind, darf der Eintrag gehen
            let mut failed: HashMap<i64, String> = HashMap::new();
            let mut bin: Vec<(i64, PathBuf)> = Vec::new();
            for r in rows.iter().filter(|r| uses[&path_key(&r.path)] == 1) {
                let target = match (r.state, files) {
                    (State::Done, FileMode::Keep) => continue,
                    (State::Done, FileMode::Trash) => {
                        bin.push((r.id, r.path.clone()));
                        continue;
                    }
                    (State::Done, FileMode::Delete) => r.path.clone(),
                    _ => velo_engine::part_path(&r.path),
                };
                if let Err(e) = std::fs::remove_file(&target)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    failed.insert(r.id, format!("Datei lässt sich nicht löschen: {e}"));
                }
            }
            if !bin.is_empty() {
                let trash = self.inner.trash.lock().unwrap().clone();
                let paths: Vec<PathBuf> = bin.iter().map(|(_, p)| p.clone()).collect();
                let results = tokio::task::spawn_blocking(move || trash(&paths))
                    .await
                    .unwrap_or_else(|e| vec![Err(e.to_string()); bin.len()]);
                for ((id, _), r) in bin.iter().zip(results) {
                    if let Err(reason) = r {
                        failed.insert(*id, reason);
                    }
                }
            }
            let ids: HashSet<i64> = rows.iter().map(|r| r.id).filter(|id| !failed.contains_key(id)).collect();
            out.removed = rows.iter().map(|r| r.id).filter(|id| ids.contains(id)).collect();
            out.failed = failed.into_iter().map(|(id, reason)| NotRemoved { id, reason }).collect();
            let wanted = |r: &DownloadRow| ids.contains(&r.id);
            let gone = self.drop_rows(wanted, |finished| !finished || files != FileMode::Keep).await?;
            self.delete_files(&gone)?;
        }
        self.launch(unix_seconds());
        Ok(out)
    }

    /// Reiht alle pausierten und fehlgeschlagenen wieder ein.
    pub async fn resume_all(&self) -> Result<()> {
        let _queue = self.inner.queue.lock().await;
        self.enqueue(|_| true)
    }

    /// Aufrufer halten das Queue-Lock.
    fn enqueue(&self, wanted: impl Fn(i64) -> bool) -> Result<()> {
        self.save_late()?;
        {
            let st = self.inner.store.lock().unwrap();
            for r in st.list()? {
                if wanted(r.id) && matches!(r.state, State::Paused | State::Failed) {
                    self.wake(&r);
                    st.set_state(r.id, State::Queued, None)?;
                    self.inner.retries.lock().unwrap().remove(&r.id);
                    self.inner.no_space.lock().unwrap().remove(&r.id);
                }
            }
        }
        self.launch(unix_seconds());
        Ok(())
    }

    /// Startet wartende Downloads, solange Plaetze frei sind, und wartet, bis alle Starts
    /// entschieden sind. Im Betrieb uebernimmt das `spawn_loop`, ohne zu warten.
    pub async fn fill_slots(&self) {
        self.fill_slots_with_clock(unix_seconds).await;
    }

    async fn fill_slots_with_clock(&self, clock: impl Fn() -> i64) {
        self.pause_due(clock()).await;
        self.tend().await;
        self.launch(clock());
        while !self.inner.starting.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Faellige Pausentermine ausfuehren.
    async fn pause_due(&self, now: i64) {
        let due = { self.inner.store.lock().unwrap().due_pauses(now) };
        for id in due.unwrap_or_default() {
            let _queue = self.inner.queue.lock().await;
            if let Err(e) = self.pause_row(id).await {
                eprintln!("Geplante Pause für Download {id} fehlgeschlagen: {e}");
            }
        }
    }

    /// Merkt den naechsten Versuch vor. `false`: zu oft vergeblich.
    fn try_later(&self, id: i64, progress: bool) -> bool {
        let mut retries = self.inner.retries.lock().unwrap();
        let (tries, busy) = retries.get(&id).filter(|_| !progress).map_or((0, 0), |r| (r.tries, r.busy));
        let tries = tries + 1;
        if tries > MAX_TRIES {
            retries.remove(&id);
            return false;
        }
        let wait = Duration::from_secs((5u64 << tries.min(7).saturating_sub(1)).min(300));
        retries.insert(id, Retry { at: Instant::now() + wait, tries, busy });
        true
    }

    /// Server ausgelastet: Wartezeit (s) bis zum naechsten Versuch, `None`: zu oft vergeblich.
    fn wait_for_server(&self, id: i64, progress: bool, named: Option<u64>) -> Option<u64> {
        let mut retries = self.inner.retries.lock().unwrap();
        let (tries, busy) = retries.get(&id).filter(|_| !progress).map_or((0, 0), |r| (r.tries, r.busy));
        let busy = busy + 1;
        if busy > MAX_BUSY {
            retries.remove(&id);
            return None;
        }
        // Der Termin selbst steht in der Datenbank
        retries.insert(id, Retry { at: Instant::now(), tries, busy });
        Some(busy_wait(busy, named))
    }

    /// Geht es nur gerade nicht, etwa weil der Server ausgelastet ist oder die Verbindung fehlt?
    /// Dann, wie der Eintrag darauf wartet. `None`: Der Fehler gilt, oder es war zu oft vergeblich.
    fn postpone(&self, id: i64, e: &Error) -> Option<End> {
        if let Error::HosterWait(seconds) = e {
            return Some(End::later(id, *seconds, None));
        }
        if let Some(seconds) = e.crowded() {
            return Some(End::later(id, seconds, Some(BUSY)));
        }
        if let Some(named) = e.busy() {
            return self.wait_for_server(id, false, named).map(|seconds| End::later(id, seconds, Some(BUSY)));
        }
        (e.is_lost() && self.try_later(id, false)).then(|| End::new(id, State::Queued, Some(OFFLINE)))
    }

    /// Dateien, die fuer „Ersetzen“ kurz zur Seite gelegt sind. Ueberlebt einen Absturz.
    pub fn remember_aside(&self, path: &Path) -> Result<()> {
        let st = self.inner.store.lock().unwrap();
        let mut all: Vec<PathBuf> = st.get_kv(ASIDE_KEY)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        all.retain(|p| p != path);
        all.push(path.into());
        // Aeltere sind laengst zurueck
        let from = all.len().saturating_sub(100);
        Ok(st.set_kv(ASIDE_KEY, &serde_json::to_string(&all[from..]).expect("Pfade sind serialisierbar"))?)
    }

    pub fn take_aside(&self) -> Vec<PathBuf> {
        let st = self.inner.store.lock().unwrap();
        let all = st.get_kv(ASIDE_KEY).ok().flatten().and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        let _ = st.delete_kv(ASIDE_KEY);
        all
    }

    /// Vermerk der Oberflaeche, ueberlebt einen Neustart.
    pub fn note(&self, key: &str) -> Result<Option<String>> {
        Ok(self.inner.store.lock().unwrap().get_kv(key)?)
    }

    /// `None` loescht den Vermerk.
    pub fn set_note(&self, key: &str, value: Option<&str>) -> Result<()> {
        let st = self.inner.store.lock().unwrap();
        Ok(value.map_or_else(|| st.delete_kv(key), |v| st.set_kv(key, v))?)
    }

    /// Startet wartende Downloads gleichzeitig in der Reihenfolge der Warteschlange, einen von
    /// Hand gestarteten davor. Wartet nie.
    fn launch(&self, now: i64) {
        // Nimmt die Datenbank gerade nichts an, scheiterte jeder Start nach langem Warten
        if self.net_guard().is_err() || self.has_unsaved() {
            return;
        }
        let max = self.parallel_limit();
        let mut starting = self.inner.starting.lock().unwrap();
        let active = self.active_with(&starting);
        let free = max.saturating_sub(active.len());
        if free == 0 {
            return;
        }
        self.wake_crowd();
        let Ok(rows) = self.ready_rows(now, |id| active.contains(&id)) else { return };
        for row in rows.into_iter().take(free) {
            let serial = self.inner.serial.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (me, id) = (self.clone(), row.id);
            // Der Task traegt sich selbst aus; er kommt erst dran, wenn `starting` frei ist
            let task = tokio::spawn(async move { me.start_one(row, serial).await });
            starting.insert(id, (serial, task.abort_handle()));
        }
    }

    /// Was jetzt starten koennte, sobald ein Platz frei ist, der Naechste zuerst.
    fn ready_rows(&self, now: i64, active: impl Fn(i64) -> bool) -> Result<Vec<DownloadRow>> {
        let mut rows = self.inner.store.lock().unwrap().list()?;
        let first = *self.inner.prefer.lock().unwrap();
        rows.sort_by_key(|r| (Some(r.id) != first, r.position, r.id));
        // Startet gerade: Laedt es schon, steht dort `Running`
        let asking: Vec<_> = rows.iter().filter(|r| r.state == State::Queued && active(r.id)).cloned().collect();
        let busy = self.inner.busy.lock().unwrap();
        rows.retain(|r| due(r, now) && !active(r.id) && !busy.contains_key(&r.id));
        let held = self.held_back();
        rows.retain(|r| !held.contains(&r.id));
        let retries = self.inner.retries.lock().unwrap();
        rows.retain(|r| Some(r.id) == first || retries.get(&r.id).is_none_or(|t| t.at <= Instant::now()));
        self.take_turns(&mut rows, &asking, first, now);
        Ok(rows)
    }

    async fn start_one(&self, row: DownloadRow, serial: u64) {
        let Err(e) = self.start_row(&row, serial).await else {
            // Der naechste vom selben Server hat vielleicht darauf gewartet
            return self.launch(unix_seconds());
        };
        let mut rejected = None;
        {
            let mut starting = self.inner.starting.lock().unwrap();
            if starting.get(&row.id).is_none_or(|(n, _)| *n != serial) {
                return; // inzwischen pausiert, entfernt oder neu gestartet
            }
            starting.remove(&row.id);
            self.note_crowd(row.id, &row.url, &e);
            let crowded = matches!(&e, Error::Engine(e) if e.is_throttle()) && {
                let running = self.inner.running.lock().unwrap().len();
                self.extra_throttled(running)
            };
            // `auto` nie unter `store` sperren: `measure` sperrt umgekehrt
            if matches!(e, Error::HosterWait(_) | Error::HosterBusy { .. }) {
                self.inner.auto.lock().unwrap().throttled(Instant::now());
            }
            // Platte voll: warten statt scheitern
            let full = match &e {
                Error::Space { bytes, .. } => Some(*bytes),
                Error::Engine(e) if e.is_disk_full() && self.try_later(row.id, false) => Some(0),
                _ => None,
            };
            let busy = e.busy();
            if e.is_lost() || busy.is_some() {
                trace::tell(|| format!("nr. {} versucht es erneut: {e}", row.id));
            }
            let end = match e {
                Error::HosterWait(_) => self.postpone(row.id, &e),
                Error::There => Some(End::new(row.id, State::Paused, Some(THERE))),
                _ if crowded => Some(End::later(row.id, busy.flatten().unwrap_or(0).max(EXTRA_RETRY), Some(BUSY))),
                // VPN waehrend des Starts weggefallen: wartet, bis es wieder da ist
                _ if self.net_guard().is_err() => None,
                // Platte voll: warten statt scheitern
                e if full.is_some() => {
                    let path = self.inner.store.lock().unwrap().get(row.id).map_or(row.path, |r| r.path);
                    let bytes = full.filter(|n| *n > 0).or(row.info.size).unwrap_or(0);
                    self.wait_for_room(row.id, &path, bytes);
                    let text = if matches!(e, Error::Space { .. }) { e } else { room::too_full(&path, bytes, bytes) };
                    Some(End::new(row.id, State::Queued, Some(&text.to_string())))
                }
                e if let Some(end) = self.expired_at_start(&row, &e) => Some(end),
                e if let Some(end) = self.postpone(row.id, &e) => Some(end),
                e => {
                    // „Erneut versuchen“ macht dort weiter, wo es aufgehoert hat
                    self.inner.anew.lock().unwrap().remove(&row.id);
                    if e.is_other_file() {
                        rejected = self.take_back(row.id);
                    }
                    let text = if busy.is_some() { STILL_BUSY.into() } else { e.to_string() };
                    Some(match &rejected {
                        Some(r) => End::new(row.id, State::Paused, Some(&r.text)),
                        None => End::new(row.id, State::Failed, Some(&text)),
                    })
                }
            };
            // Wartet weiter, ohne dass der Link etwas nuetzen konnte
            if end.as_ref().is_none_or(|e| matches!(e.state, Some((State::Queued, _)))) {
                self.inner.refresh.lock().unwrap().unused(row.id);
            }
            if let Some(end) = end {
                let _ = self.save_end(&mut self.inner.store.lock().unwrap(), end);
            }
        }
        if let Some(r) = rejected {
            self.add_rejected(r);
        }
        self.launch(unix_seconds());
    }

    /// Wie viele Downloads gerade gleichzeitig laufen duerfen.
    fn parallel_limit(&self) -> usize {
        let s = self.settings();
        if s.auto_parallel { self.inner.auto.lock().unwrap().limit(s.max_parallel) } else { s.max_parallel.max(1) }
    }

    /// Freie Plaetze und was gerade startet, laedt oder noch anhaelt.
    pub fn slots(&self) -> (usize, HashSet<i64>) {
        let limit = self.parallel_limit();
        let active = self.active();
        (limit.saturating_sub(active.len()), active)
    }

    /// Wartende, denen nur noch ein Platz fehlt. Nicht dabei: Termin, Wartezeit, voller
    /// Datentraeger, fehlendes Laufwerk, Netzausfall. `active` wie aus `slots`.
    pub fn ready(&self, active: &HashSet<i64>) -> Result<HashSet<i64>> {
        Ok(self.ready_rows(unix_seconds(), |id| active.contains(&id))?.iter().map(|r| r.id).collect())
    }

    /// Der Server lehnt ab (429/503). Laufen mehr Downloads als vom Nutzer vorgegeben, liegt es
    /// wohl daran: dann spaeter erneut versuchen statt als Fehler melden.
    fn extra_throttled(&self, running: usize) -> bool {
        let s = self.settings();
        self.inner.auto.lock().unwrap().throttled(Instant::now());
        s.auto_parallel && running >= s.max_parallel.max(1)
    }

    fn has_waiting(&self) -> bool {
        let (now, held) = (unix_seconds(), self.held_back());
        let full = self.full_hosts();
        let waits = |r: &DownloadRow| {
            due(r, now) && !held.contains(&r.id) && !self.is_moving(r.id) && !crowd::is_from(r, &full)
        };
        self.inner.store.lock().unwrap().list().is_ok_and(|rows| rows.iter().any(waits))
    }

    async fn start_row(&self, row: &DownloadRow, serial: u64) -> Result<()> {
        let mut cp = self.inner.store.lock().unwrap().load_checkpoint(row.id)?;
        // Ohne die Daten dazu ist der Stand wertlos, bei „Neu laden“ zaehlt er nicht mehr
        if cp.is_some() && (!has_data(&row.path, row.info.size) || self.inner.anew.lock().unwrap().contains(&row.id)) {
            cp = None;
        }
        if cp.is_some() {
            // Eine gemerkte Aufloesung nennt vielleicht noch den abgelaufenen Link
            self.remembered(&row.url, true);
        }
        // Server erneut fragen: Datei unveraendert?
        // Hoster-Links bei jedem Start neu aufloesen (abgelaufene Direktlinks)
        // Ist schon alles da, fehlt nur das Umbenennen: dafuer braucht es keinen Server.
        let complete = cp.as_ref().is_some_and(Vec::is_empty);
        let located = if complete {
            Located { headers: row.headers.clone(), filename: None, info: row.info.clone() }
        } else {
            self.locate(&row.url, &row.headers, true).await?
        };
        self.check_unseen(row, &located)?;
        let Located { headers: dheaders, filename: hoster_name, info: fresh } = located;
        // Die Engine startet am letzten Probe-Ziel. Zugangsdaten dafür neu eingrenzen.
        let headers = self.download_headers(&fresh.final_url, &dheaders);
        // Neue Fassung derselben Datei: von vorn. Eine ganz andere Datei: lieber anhalten.
        let mut same = complete;
        if !complete {
            let started = cp.is_some() && row.done_bytes > 0;
            // Ein ungeprueft uebernommener Link muss auch ohne Geladenes zum Eintrag gehoeren
            let unsure = self.inner.refresh.lock().unwrap().is_unsure(row.id) && !self.inner.anew.lock().unwrap().contains(&row.id);
            swapped(row, &fresh, hoster_name.as_deref(), started || unsure)?;
            if let Some(rem) = &cp {
                same = self.inner.engine.same_file(&fresh, &row.info, &headers, &row.path, rem).await?;
            }
            if started && !same && self.inner.refresh.lock().unwrap().is_strict(row.id) {
                return Err(Error::NotSame);
            }
        }
        self.link_fits(row.id)?;
        let current = |starting: &HashMap<i64, (u64, _)>| starting.get(&row.id).is_some_and(|(n, _)| *n == serial);
        // Ab hier ohne Warten, damit kein Abbruch dazwischenkommt, aber auch ohne Sperre: Ein
        // traeges Laufwerk darf die anderen nicht aufhalten. Pause und Entfernen warten auf `busy`.
        let busy = {
            let starting = self.inner.starting.lock().unwrap();
            if !current(&starting) {
                return Ok(());
            }
            self.busy(row.id)
        };
        let resume = cp.filter(|_| same);
        let mut info = fresh;
        let mut path = row.path.clone();
        if row.info.final_url.is_empty() && row.info.filename.is_empty() {
            if let Some(name) = hoster_name.map(|n| velo_engine::filename::sanitize(&n)).filter(|n| !n.is_empty()) {
                info.filename = name;
            }
            if row.path.file_name().and_then(|n| n.to_str()) != Some(&info.filename)
                && let Some(parent) = row.path.parent()
            {
                let target = self.reserve(parent, &info.filename)?;
                let saved = {
                    let st = self.inner.store.lock().unwrap();
                    st.batch(|st| {
                        st.delete_kv(&finished_key(&target))?;
                        tidy::done(st, &target)?;
                        tidy::note(st, &row.path, Rest::Name)?;
                        st.set_path_and_info(row.id, &target, &info)
                    })
                };
                if let Err(e) = saved {
                    let _ = std::fs::remove_file(&target);
                    let _ = tidy::done(&self.inner.store.lock().unwrap(), &target);
                    return Err(e.into());
                }
                if std::fs::symlink_metadata(&row.path).is_ok_and(|m| m.is_file() && m.len() == 0) {
                    let _ = std::fs::remove_file(&row.path);
                }
                let _ = tidy::done(&self.inner.store.lock().unwrap(), &row.path);
                path = target;
            }
        } else {
            info.filename = row.info.filename.clone();
        }
        self.check_space(row.id, &path, &info, resume.as_ref())?;
        // Erst den alten Stand verwerfen, dann die neue Kennung merken: Passte beides nicht
        // zusammen, wuerde der naechste Start zwei Fassungen mischen
        if resume.is_none() {
            self.inner.store.lock().unwrap().clear_checkpoint(row.id)?;
            self.inner.anew.lock().unwrap().remove(&row.id);
        }
        self.inner.store.lock().unwrap().set_info(row.id, &info)?;

        let host = crowd::host(&info.final_url);
        let mut req = Request::new(info, &path);
        req.headers = headers;
        req.connections = row.connections as usize;
        req.limit_bps = row.limit_bps;
        req.resume = resume;
        self.net_guard()?; // Schnittstelle koennte waehrend der Probe weggefallen sein
        let dl = self.inner.engine.start(req)?;
        {
            let mut starting = self.inner.starting.lock().unwrap();
            if current(&starting) {
                let mut running = self.inner.running.lock().unwrap();
                // Erst der Zustand: Sonst ueberschreibt er das Ende eines sehr kleinen Downloads
                let _ = self.inner.store.lock().unwrap().set_state(row.id, State::Running, None);
                let last_received = dl.progress_with(false).received;
                running.insert(row.id, Running { dl, path, serial, last_received, last_at: Instant::now(), speed: 0.0 });
                starting.remove(&row.id);
                self.has_room(row.id, &row.url, host);
                drop(busy);
                return Ok(());
            }
        }
        // Inzwischen angehalten: eigener Task, denn dieser hier ist schon abgebrochen
        let me = self.clone();
        tokio::spawn(async move {
            let _ = me.settle(busy.id, dl, None, None).await;
            drop(busy);
            me.launch(unix_seconds());
        });
        Ok(())
    }

    /// Aktueller Status aller laufenden Downloads. Raeumt fertige Downloads ab.
    /// `with_segments`: Segmentdaten mitschicken (fuer den Visualizer).
    pub fn tick(&self, with_segments: bool) -> Vec<Tick> {
        self.save_late_sometimes();
        let mut out = std::mem::take(&mut *self.inner.ended.lock().unwrap());
        let mut finished = Vec::new();
        let (mut moved, mut secs, count) = (0, 0.0f64, self.inner.running.lock().unwrap().len());
        {
            let mut running = self.inner.running.lock().unwrap();
            for (&id, run) in running.iter_mut() {
                // Erst das Ergebnis: sonst fehlen im Stand die letzten Bytes
                let result = run.dl.try_result();
                let p = run.dl.progress_with(with_segments);
                let now = Instant::now();
                let dt = now.duration_since(run.last_at).as_secs_f64();
                if dt >= 0.05 {
                    moved += p.received - run.last_received;
                    secs = secs.max(dt);
                    let inst = (p.received - run.last_received) as f64 / dt;
                    // exponentielle Glaettung, reagiert in ~1 s
                    let a = (dt / 0.8).min(1.0);
                    run.speed = run.speed * (1.0 - a) + inst * a;
                    run.last_received = p.received;
                    run.last_at = now;
                }
                let (state, error) = match &result {
                    None => (State::Running, None),
                    Some(Ok(())) => (State::Done, None),
                    Some(Err(velo_engine::Error::Cancelled)) => (State::Paused, None),
                    Some(Err(e)) => (State::Failed, Some(e.to_string())),
                };
                if let Some(r) = &result {
                    let throttled = matches!(r, Err(e) if e.is_throttle());
                    let busy = r.as_ref().err().and_then(busy_server);
                    let lost = matches!(r, Err(e) if lost_connection(e));
                    let full = matches!(r, Err(e) if e.is_disk_full());
                    // Ohne Fortsetzen faengt der naechste Versuch bei null an: Das Empfangene zaehlt nicht
                    let progress = p.received > 0 && run.dl.can_resume();
                    let expired = matches!(r, Err(e) if e.is_expired());
                    finished.push((id, out.len(), throttled, busy, all_loaded(&p), lost, progress, full, unsynced(r), expired));
                }
                out.push(Tick {
                    id,
                    state,
                    done: p.done,
                    total: p.total,
                    speed: if state == State::Running { run.speed } else { 0.0 },
                    connections: p.connections,
                    segments: with_segments.then_some(p.segments),
                    error,
                });
            }
            // Noch unter der Sperre eintragen: Pause und Entfernen sehen so nie einen Download,
            // der weder laeuft noch beendet ist.
            let mut left = running.len() - finished.len();
            for &(id, at, throttled, busy, complete, lost, progress, full, unsynced, expired) in &finished {
                let run = running.remove(&id);
                let t: &mut Tick = &mut out[at];
                // Laeuft nur noch das Extra zu viel? Dann nicht als Fehler werten.
                let extra = throttled && left >= self.settings().max_parallel.max(1) && self.extra_throttled(left);
                let mut wait = None;
                if extra {
                    wait = Some(busy.flatten().unwrap_or(0).max(EXTRA_RETRY));
                    left += 1;
                } else if let Some(named) = busy
                    && !complete
                {
                    trace::tell(|| format!("nr. {id} versucht es erneut: {}", t.error.as_deref().unwrap_or_default()));
                    wait = self.wait_for_server(id, progress, named);
                    t.error = Some(STILL_BUSY.into());
                }
                if wait.is_some() {
                    (t.state, t.error) = (State::Queued, Some(BUSY.into()));
                }
                if lost
                    && !complete
                    && self.try_later(id, progress)
                {
                    trace::tell(|| format!("nr. {id} versucht es erneut: {}", t.error.as_deref().unwrap_or_default()));
                    (t.state, t.error) = (State::Queued, Some(OFFLINE.into()));
                }
                if full
                    && let Some(run) = &run
                    && self.try_later(id, run.last_received > 0)
                {
                    let rest = t.total.unwrap_or(0).saturating_sub(t.done);
                    self.wait_for_room(id, &run.path, rest);
                    (t.state, t.error) = (State::Queued, Some(room::too_full(&run.path, rest, rest).to_string()));
                }
                if expired
                    && !complete
                    && let Some(run) = &run
                    && let Some((state, error)) = self.expired_while_loading(id, t.done, &run.dl)
                {
                    trace::tell(|| format!("nr. {id}: Link abgelaufen, weiter als {state:?}"));
                    (t.state, t.error) = (state, error.map(Into::into));
                }
                if t.state == State::Queued && !expired {
                    self.inner.refresh.lock().unwrap().unused(id);
                }
                // Auch ohne Erfolg: Fehlt nur noch das Umbenennen, holt es der naechste Start nach.
                // Es sei denn, die Platte hat das Schreiben nicht bestaetigt.
                let done = t.state == State::Done || complete && !unsynced;
                let loaded = if done { Loaded::Missing(vec![], t.done) } else { Loaded::Keep };
                let retry_at = wait.map(retry_deadline);
                let end = End { loaded, retry_at, ..End::new(id, t.state, t.error.as_deref()) };
                // Nicht warten: Geht es gerade nicht, holt es `save_late_sometimes` nach
                let _ = self.inner.store.lock().unwrap().without_waiting(|st| self.save_end(st, end));
                if !done && !unsynced && let Some(run) = run {
                    self.save_rest(id, run.dl);
                }
            }
        }
        let more = self.settings().auto_parallel
            && (secs > 0.0 || count == 0)
            && self.inner.auto.lock().unwrap().measure(Instant::now(), secs, moved, count, || self.has_waiting());
        if more || !finished.is_empty() {
            self.launch(unix_seconds());
        }
        out
    }

    /// Nach einem Fehler: Der letzte Zwischenstand ist bis zu 3 Sekunden alt, seitdem Geladenes soll
    /// nicht verloren sein. Bis es gesichert ist, startet der Download nicht neu. Nur aufrufen,
    /// solange `running` gesperrt ist.
    fn save_rest(&self, id: i64, dl: Download) {
        let Some((rest, done, file)) = dl.checkpoint_parts().filter(|(_, done, _)| *done > 0) else { return };
        let (me, busy) = (self.clone(), self.busy(id));
        tokio::spawn(async move {
            let synced = tokio::task::spawn_blocking(move || file.sync_data()).await;
            drop(dl);
            if matches!(synced, Ok(Ok(()))) {
                let end = End { id, loaded: Loaded::Missing(rest, done), state: None, retry_at: None };
                let _ = me.save_end(&mut me.inner.store.lock().unwrap(), end);
            }
            drop(busy);
            me.launch(unix_seconds());
        });
    }

    /// Sichert den Stand aller laufenden Downloads (Daten erst syncen, dann speichern).
    pub async fn checkpoint_all(&self) {
        let parts: Vec<_> = {
            let running = self.inner.running.lock().unwrap();
            running.iter().filter_map(|(&id, r)| r.dl.checkpoint_parts().map(|p| (id, p))).collect()
        };
        for (id, (rem, done, file)) in parts {
            let same_file = file.clone();
            let synced = tokio::task::spawn_blocking(move || file.sync_data()).await;
            // Inzwischen fertig, pausiert oder neu gestartet: deren Stand ist neuer
            let running = self.inner.running.lock().unwrap();
            let same = running
                .get(&id)
                .and_then(|r| r.dl.checkpoint_parts())
                .is_some_and(|(.., f)| Arc::ptr_eq(&f, &same_file));
            if same && matches!(synced, Ok(Ok(()))) {
                // `running` ist gesperrt, und in 3 Sekunden kommt der naechste Stand
                let _ = self.inner.store.lock().unwrap().without_waiting(|st| st.save_checkpoint(id, &rem, done));
            }
        }
    }

    /// Hintergrund-Schleife: ~30 Updates/s an `sink`, alle 3 Sekunden ein Checkpoint.
    pub fn spawn_loop(&self, sink: impl Fn(Vec<Tick>) + Send + Sync + 'static) -> tokio::task::JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            let mut iv = tokio::time::interval(Duration::from_millis(33));
            iv.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut n: u64 = 0;
            loop {
                iv.tick().await;
                n += 1;
                let ticks = me.tick(n.is_multiple_of(6));
                if !ticks.is_empty() {
                    sink(ticks);
                }
                if n.is_multiple_of(30) {
                    // Nebenher: eine langsame Platte darf weder Anzeige noch VPN-Pruefung aufhalten
                    use std::sync::atomic::Ordering::SeqCst;
                    if n.is_multiple_of(90) && !me.inner.saving.swap(true, SeqCst) {
                        let me = me.clone();
                        tokio::spawn(async move {
                            me.checkpoint_all().await;
                            me.inner.saving.store(false, SeqCst);
                        });
                    }
                    if me.settings().interface.is_some() || me.net_status().ip.is_some() {
                        me.check_network().await;
                    }
                    let me = me.clone();
                    tokio::spawn(async move {
                        me.pause_due(unix_seconds()).await;
                        me.tend().await;
                        me.launch(unix_seconds());
                    });
                }
            }
        })
    }
}

/// Aus der Liste entfernt, Dateien noch nicht aufgeraeumt.
struct Gone {
    path: PathBuf,
    finished: bool,
    delete: bool,
    /// Schon Daten geladen
    started: bool,
}

/// Bricht ab und wartet das Ende ab. Danach stehen alle empfangenen Bytes in der Datei.
/// `Ok` heisst: trotzdem fertig geworden.
async fn halt(mut dl: Download) -> (Download, velo_engine::Result<()>) {
    dl.cancel();
    loop {
        if let Some(r) = dl.try_result() {
            return (dl, r);
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

/// Alle Bytes da? Scheitert der Download dann noch, fehlt nur das Umbenennen.
fn all_loaded(p: &velo_engine::Progress) -> bool {
    p.done > 0 && p.total == Some(p.done)
}

/// Geladen, aber die Platte hat es nicht bestaetigt.
fn unsynced(r: &velo_engine::Result<()>) -> bool {
    matches!(r, Err(velo_engine::Error::Sync(_)))
}

fn drop_row(st: &Store, row: DownloadRow, delete: impl Fn(bool) -> bool) -> Result<Gone> {
    let finished = row.state == State::Done;
    let delete = delete(finished);
    let key = finished_key(&row.path);
    if finished && delete {
        st.delete_kv(&key)?;
    } else if finished && let Some(v) = finished_value(&row.info) {
        // Fertige Dateien auch spaeter wiedererkennen
        st.set_kv(&key, &v)?;
    }
    if !finished {
        tidy::note(st, &row.path, if delete { Rest::Part } else { Rest::Name })?;
    }
    relocate::forget(st, row.id)?;
    refresh::forget_unsure(st, row.id)?;
    st.delete_kv(&unseen_key(row.id))?;
    st.delete(row.id)?;
    Ok(Gone { path: row.path, finished, delete, started: row.done_bytes > 0 })
}

fn file_len(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len())
}

/// Liegen die Daten zu einem Checkpoint noch da? Staende aus 0.3.2 stehen direkt im Ziel.
fn has_data(path: &Path, size: Option<u64>) -> bool {
    size.is_some() && file_len(&velo_engine::part_path(path)).or_else(|| file_len(path)) == size
}

/// Fehler, wenn der Link inzwischen zu einer anderen Datei fuehrt: anderer Archivteil als
/// gespeichert oder, sobald etwas geladen ist (`started`), eine andere Groesse.
fn swapped(row: &DownloadRow, now: &ProbeInfo, page_name: Option<&str>, started: bool) -> Result<()> {
    let part = |names: [Option<&str>; 2]| {
        names.into_iter().flatten().find_map(|n| Some((velo_links::part_number(n)?, n.to_string())))
    };
    let before = part([Some(&row.info.filename), row.path.file_name().and_then(|n| n.to_str())]);
    if let (Some((a, old)), Some((b, new))) = (before, part([Some(&now.filename), page_name]))
        && a != b
    {
        return Err(Error::OtherPart { old, new });
    }
    match (row.info.size, now.size) {
        (Some(old), Some(new)) if started && old != new => Err(Error::OtherSize { old, new }),
        _ => Ok(()),
    }
}

/// Gleiche Fassung laut ETag, sonst laut Datum? `None`, wenn einer Seite die Angabe fehlt.
fn same_version(etag: &Option<String>, date: &Option<String>, info: &ProbeInfo) -> Option<bool> {
    match (etag, &info.etag) {
        (Some(a), Some(b)) => Some(a.trim_start_matches("W/") == b.trim_start_matches("W/")),
        _ => Some(date.as_ref()? == info.last_modified.as_ref()?),
    }
}

/// Ist die Datei, die der Server unter `url` als `name` nennt, die dieses Eintrags?
fn is_same(r: &DownloadRow, url: &str, name: &str, info: &ProbeInfo) -> bool {
    let version = same_version(&r.info.etag, &r.info.last_modified, info);
    // Bis 0.5.3 blieben tarnende Zeichen im Namen
    let is_name = |n: &str| n == name || velo_engine::filename::sanitize(n) == name;
    let named = is_name(&r.info.filename) || r.path.file_name().and_then(|n| n.to_str()).is_some_and(is_name);
    // Ohne Groesse muss die Kennung uebereinstimmen
    let known_url = r.url == url && r.state == State::Done && (info.size.is_some() || version == Some(true));
    r.info.size == info.size && version != Some(false) && (known_url || named && info.size.is_some_and(|s| s > 0))
}

/// Vermerk fuer `check_unseen`
fn unseen_key(id: i64) -> String {
    format!("unbesehen:{id}")
}

/// Windows unterscheidet bei Pfaden keine Gross- und Kleinschreibung.
fn path_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

type Trash = Arc<dyn Fn(&[PathBuf]) -> Vec<std::result::Result<(), String>> + Send + Sync>;

/// Schiebt `ids` als Block vor `before`. Gibt es `before` nicht mehr, kommt der Block nach vorn.
fn place(order: &[i64], ids: &[i64], before: Option<i64>) -> Vec<i64> {
    let block: Vec<i64> = ids.iter().copied().filter(|id| order.contains(id)).collect();
    let mut rest: Vec<i64> = order.iter().copied().filter(|id| !block.contains(id)).collect();
    let at = match before {
        None => rest.len(),
        Some(b) => rest.iter().position(|&id| id == b).unwrap_or(0),
    };
    rest.splice(at..at, block);
    rest
}

/// Der Pfad mit der Schreibweise auf der Platte.
fn real_case(path: PathBuf) -> PathBuf {
    let key = path_key(&path);
    let files = path.parent().and_then(|d| d.read_dir().ok()).into_iter().flatten().flatten();
    files.map(|f| f.path()).find(|p| path_key(p) == key).unwrap_or(path)
}

fn finished_key(path: &Path) -> String {
    format!("fertig:{}", path_key(path))
}

/// Vermerk zu einer fertigen Datei: Groesse, ETag und Datum, je eine Zeile.
fn finished_value(info: &ProbeInfo) -> Option<String> {
    let text = |s: &Option<String>| s.clone().unwrap_or_default();
    Some(format!("{}\n{}\n{}", info.size?, text(&info.etag), text(&info.last_modified)))
}

/// Passt der Vermerk zur Datei auf dem Server? Bis 0.3.2 stand dort nur die Groesse.
fn is_finished(known: &str, size: u64, info: &ProbeInfo) -> bool {
    let mut lines = known.split('\n');
    let same_size = lines.next() == Some(size.to_string().as_str());
    let mut next = || lines.next().filter(|l| !l.is_empty()).map(str::to_string);
    let (etag, date) = (next(), next());
    same_size && same_version(&etag, &date, info) != Some(false)
}

/// Liegt am Ziel dieses fertigen Eintrags etwas, das er nicht selbst geladen hat? `later`: Ein
/// anderer Eintrag wurde dort nach ihm fertig. `known`: Vermerk eines aus der Liste entfernten.
fn is_foreign(row: &DownloadRow, later: bool, known: Option<&str>) -> bool {
    let size = row.info.size.unwrap_or(row.done_bytes);
    // Nennt der Vermerk eine andere Groesse, meint er eine Datei, die laengst weg ist
    let other = |k: &str| k.split('\n').next() == Some(&size.to_string()) && !is_finished(k, size, &row.info);
    std::fs::symlink_metadata(&row.path).is_ok()
        && (later || file_len(&row.path) != Some(size) || known.is_some_and(other))
}

/// Wartet und darf jetzt starten?
fn due(r: &DownloadRow, now: i64) -> bool {
    r.state == State::Queued
        && r.retry_at.is_none_or(|at| at <= now)
        && r.scheduled_at.is_none_or(|at| at <= now)
        && r.pause_at.is_none_or(|at| at > now)
}

/// Den Termin nach einer Ablehnung darf der Nutzer ueberspringen, die Frist eines Hosters nicht.
fn skip_busy(st: &Store, row: &DownloadRow) -> velo_store::Result<()> {
    if row.error.as_deref() == Some(BUSY) { st.undefer(row.id) } else { Ok(()) }
}

fn unix_seconds() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

fn validate_schedule(at: Option<i64>, label: &str) -> Result<()> {
    if at.is_some_and(|at| at <= unix_seconds() || at > 253402300799) {
        return Err(Error::Schedule(format!("Der {label} muss in der Zukunft liegen.")));
    }
    Ok(())
}

fn validate_schedule_order(start: Option<i64>, pause: Option<i64>) -> Result<()> {
    if let (Some(start), Some(pause)) = (start, pause)
        && pause <= start
    {
        return Err(Error::Schedule("Der Pausentermin muss nach dem Starttermin liegen.".into()));
    }
    Ok(())
}

fn retry_deadline(seconds: u64) -> i64 {
    // Aufrunden, damit selbst eine Vorgabe von 0 s keine enge Wiederholungsschleife erzeugt.
    unix_seconds() + seconds.min(MAX_WAIT) as i64 + 1
}

/// `name.ext`, `name (1).ext`, `name (2).ext`, ...
fn names(dir: &Path, name: &str) -> impl Iterator<Item = PathBuf> {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    std::iter::once(dir.join(name)).chain((1..).map(move |i| dir.join(format!("{stem} ({i}){ext}"))))
}

/// Erster freier Name: `name.ext`, sonst `name (1).ext`, `name (2).ext`, ...
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    names(dir, name).find(|p| !p.exists()).unwrap()
}

/// Baut eine HeaderMap; ungueltige Namen/Werte werden still verworfen.
fn header_map(h: &[(String, String)]) -> velo_engine::header::HeaderMap {
    use velo_engine::header::{HeaderMap, HeaderName, HeaderValue};
    let mut m = HeaderMap::new();
    for (k, v) in h {
        if let (Ok(k), Ok(v)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
            m.insert(k, v);
        }
    }
    m
}

#[cfg(test)]
mod scheduler_tests;

#[cfg(test)]
mod busy_tests;
#[cfg(test)]
mod crowd_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alte_einstellungen_ohne_sprache_folgen_windows() {
        let mut v = serde_json::to_value(Settings::new("C:/dl".into())).unwrap();
        v.as_object_mut().unwrap().remove("language");
        assert_eq!(serde_json::from_value::<Settings>(v).unwrap().language, "auto");
    }

    #[test]
    fn alte_einstellungen_fragen_vor_dem_entpacken_und_lassen_teile_liegen() {
        let mut v = serde_json::to_value(Settings::new("C:/dl".into())).unwrap();
        for key in ["unpack", "after_unpack"] {
            v.as_object_mut().unwrap().remove(key);
        }
        let old = serde_json::from_value::<Settings>(v).unwrap();
        assert_eq!(old, Settings::new("C:/dl".into()), "wie bei einer neuen Installation");
        let v = serde_json::to_value(old).unwrap();
        assert_eq!((&v["unpack"], &v["after_unpack"]), (&"ask".into(), &"keep".into()));
    }

    #[test]
    fn einstellungen_zum_entpacken_ueberleben_das_speichern() {
        for (unpack, after) in [("auto", "trash"), ("never", "delete")] {
            let mut v = serde_json::to_value(Settings::new("C:/dl".into())).unwrap();
            v["unpack"] = unpack.into();
            v["after_unpack"] = after.into();
            let s = serde_json::from_value::<Settings>(v).unwrap();
            let v = serde_json::to_value(s).unwrap();
            assert_eq!((&v["unpack"], &v["after_unpack"]), (&unpack.into(), &after.into()));
        }
    }

    #[test]
    fn alte_einstellungen_behalten_den_gewohnten_look_ohne_effekte() {
        let mut v = serde_json::to_value(Settings::new("C:/dl".into())).unwrap();
        v.as_object_mut().unwrap().remove("look");
        let old = serde_json::from_value::<Settings>(v).unwrap();
        assert_eq!(old, Settings::new("C:/dl".into()), "wie bei einer neuen Installation");
        assert_eq!(serde_json::to_value(old.look).unwrap(), serde_json::json!({ "theme": "standard", "own": {}, "saved": [], "motion": "full", "wobble": false, "genie": false, "burn": false }));
    }

    #[test]
    fn selbst_getauschte_bausteine_ueberleben_das_speichern_auch_unbekannte() {
        let mut v = serde_json::to_value(Settings::new("C:/dl".into())).unwrap();
        v["look"] = serde_json::json!({ "theme": "liquid", "own": { "controls": "windows", "kommt_erst_noch": "x" }, "wobble": true, "saved": [{ "name": "Meins", "theme": "aero", "own": { "bar": "flat" } }] });
        let look = serde_json::from_value::<Settings>(v).unwrap().look;
        assert_eq!((look.theme.as_str(), look.own["controls"].as_str(), look.own["kommt_erst_noch"].as_str()), ("liquid", "windows", "x"));
        assert_eq!((look.motion.as_str(), look.wobble, look.genie, look.burn), ("full", true, false, false));
        assert_eq!((look.saved[0].name.as_str(), look.saved[0].theme.as_str(), look.saved[0].own["bar"].as_str()), ("Meins", "aero", "flat"));
    }

    #[test]
    fn videoseite_ohne_datei_sagt_das_deutlich() {
        let info = ProbeInfo {
            final_url: String::new(),
            size: None,
            ranges: false,
            etag: None,
            last_modified: None,
            filename: "watch".into(),
            content_type: Some("text/html".into()),
        };
        let check = |kind| {
            let mut c = LinkCheck {
                url: String::new(),
                kind,
                status: LinkStatus::Unsupported,
                size: None,
                filename: None,
                content_type: None,
                resumable: false,
                message: None,
                children: vec![],
                retry_at: None,
                optional: false,
            };
            c.page(&info);
            (c.kind, c.status, c.message.is_some())
        };
        use velo_links::Kind;
        assert_eq!(check(Kind::Video), (Kind::Video, LinkStatus::Unsupported, true));
        assert_eq!(check(Kind::Page), (Kind::Page, LinkStatus::Online, false));
    }

    #[test]
    fn wach_halten_und_benachrichtigen_sind_von_haus_aus_an() {
        let mut v = serde_json::to_value(Settings::new("C:/dl".into())).unwrap();
        for key in ["keep_awake", "notify"] {
            assert_eq!(v.as_object_mut().unwrap().remove(key), Some(true.into()));
        }
        let s: Settings = serde_json::from_value(v).unwrap();
        assert!(s.keep_awake && s.notify, "auch mit Einstellungen aus einer aelteren Version");
    }

    #[test]
    fn vermerke_lassen_sich_setzen_und_loeschen() {
        let m = Manager::with_store(Store::open_in_memory().unwrap(), Settings::new("C:/dl".into())).unwrap();
        assert_eq!(m.note("x").unwrap(), None);
        m.set_note("x", Some("1")).unwrap();
        assert_eq!(m.note("x").unwrap().as_deref(), Some("1"));
        m.set_note("x", None).unwrap();
        assert_eq!(m.note("x").unwrap(), None);
    }

    /// Frueher zaehlten laufende Downloads gar nicht, sobald einer auf einem anderen Laufwerk lag.
    #[cfg(windows)]
    #[test]
    fn platzbedarf_zaehlt_pro_laufwerk() {
        let others = [("C:/a/1", 10), ("D:/b/2", 200), ("c:\\x\\3", 5)].map(|(p, n)| (Path::new(p), n));
        let sum = |p: &str| room::pending_on_drive(Path::new(p), others.into_iter());
        assert_eq!((sum("C:/neu"), sum("d:\\neu"), sum("E:/neu")), (15, 200, 0));
    }

    #[test]
    fn verschieben_als_block() {
        let o = [1, 2, 3, 4, 5];
        assert_eq!(place(&o, &[4, 5], Some(2)), [1, 4, 5, 2, 3]);
        assert_eq!(place(&o, &[1, 3], None), [2, 4, 5, 1, 3]);
        assert_eq!(place(&o, &[3], Some(99)), [3, 1, 2, 4, 5], "Ziel weg: nach vorn");
        assert_eq!(place(&o, &[99], Some(1)), o, "unbekannt");
    }

    #[test]
    fn vermerk_aus_alter_version_bleibt_gueltig() {
        let info = |etag: Option<&str>, date: Option<&str>| ProbeInfo {
            final_url: String::new(),
            size: Some(7),
            ranges: true,
            etag: etag.map(Into::into),
            last_modified: date.map(Into::into),
            filename: String::new(),
            content_type: None,
        };
        assert!(is_finished("7", 7, &info(Some("a"), Some("Mo"))));
        assert!(!is_finished("8", 7, &info(None, None)));
        let v = finished_value(&info(Some("W/a"), Some("Mo"))).unwrap();
        assert!(is_finished(&v, 7, &info(Some("a"), Some("Di"))), "ETag entscheidet");
        assert!(!is_finished(&v, 7, &info(Some("b"), Some("Mo"))));
        assert!(is_finished(&v, 7, &info(None, Some("Mo"))));
        assert!(!is_finished(&v, 7, &info(None, Some("Di"))));
        assert!(is_finished(&v, 7, &info(None, None)));
    }
}
