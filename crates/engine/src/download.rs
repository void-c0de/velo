//! Download-Ablauf: Worker mit dynamischer Segmentierung, gepuffertes Schreiben,
//! Retry mit Backoff, adaptives Verbindungslimit pro Host.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{self, HeaderMap, HeaderValue};
use serde::Serialize;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::crew::{Crew, Hand};
use crate::error::{Crowd, Error, Result};
use crate::fault::{Fault, Faults, Step};
use crate::hosts::{Member, SharedHost};
use crate::limiter::RateLimiter;
use crate::plan::{Job, Plan};
use crate::probe::{self, ProbeInfo};
use crate::version::{Compare, Content, Version, content_range, loaded};

/// Schreibpuffer pro Verbindung.
const BUF: usize = 1 << 20;
/// So viele 429 in Folge gelten bei einer bewaehrten Verbindung als voruebergehend.
pub(crate) const TRANSIENT_THROTTLES: u32 = 3;
/// So viele in Folge, also nach einigen Sekunden, liegen nicht mehr an Resten beim Server.
const FIRM_THROTTLES: u32 = 4;
const MAX_RETRIES: u32 = 8;
const MAX_PAUSE: Duration = Duration::from_secs(15);
/// Einen abgelaufenen Link macht Warten nicht wieder gueltig
const EXPIRED_RETRIES: u32 = 2;
/// So oft wird bei fremden Kennungen der Inhalt verglichen. Passt er jedes Mal, taugen die ETags
/// dieses Servers nichts (manche nennen in jeder Antwort einen neuen), nach ebenso vielen
/// weiteren Vergleichen auch sein Datum nicht.
const MAX_CHECKS: u32 = 3;
/// Spaetestens so oft wird geschrieben (Fortschritt und Checkpoint bleiben frisch).
const FLUSH_EVERY: Duration = Duration::from_millis(100);
/// So oft schaut ein Download, ob er mehr Verbindungen haben darf.
const REFILL_EVERY: Duration = Duration::from_millis(500);
/// So lange wartet eine abgelehnte Verbindung, ob der Server eine andere annimmt.
const FIRST_ANSWER: Duration = Duration::from_millis(250);
/// So oft fragt `probe` nach, waehrend andere Downloads Plaetze abgeben, zusammen einige Sekunden.
const PROBE_RETRIES: u32 = 4;
/// So lange bleibt der Platz nach so einer Anfrage frei, damit der Download auch starten kann.
const KEEP_PLACE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub user_agent: String,
    pub connect_timeout: Duration,
    /// Max. Wartezeit auf das naechste Datenpaket.
    pub read_timeout: Duration,
    /// z. B. `http://host:3128` oder `socks5://host:1080`. Gilt nicht bei `bind`.
    pub proxy: Option<String>,
    /// Ausgehende Verbindungen nur ueber diese lokale Adresse (z. B. die des VPN-Adapters).
    pub bind: Option<std::net::IpAddr>,
    /// HTTP/2 buendelt alle Segmente in einer TCP-Verbindung; Server drosseln aber pro
    /// Verbindung. Darum standardmaessig HTTP/1.1, wie bei IDM.
    pub http2: bool,
    /// So lange gilt ein gelerntes Verbindungslimit, dann probiert Velo eine Verbindung mehr.
    pub relearn: Duration,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            user_agent: format!("Velo/{}", env!("CARGO_PKG_VERSION")),
            connect_timeout: Duration::from_secs(15),
            read_timeout: Duration::from_secs(30),
            proxy: None,
            bind: None,
            http2: false,
            relearn: Duration::from_secs(600),
        }
    }
}

pub struct Engine {
    /// Wird bei geaenderter Bindung ersetzt; laufende Downloads behalten ihren Client.
    client: std::sync::RwLock<reqwest::Client>,
    cfg: Mutex<EngineConfig>,
    global: Arc<RateLimiter>,
    /// Gelerntes Verbindungslimit und laufende Downloads pro Host.
    hosts: Mutex<HashMap<String, SharedHost>>,
    faults: Faults,
}

/// Teildatei zu einem Ziel: Endung angehaengt, damit `a.zip` und `a.rar` sich nicht treffen.
/// Erst die fertige Datei bekommt ihren richtigen Namen.
pub fn part_path(target: &Path) -> PathBuf {
    let mut p = target.as_os_str().to_owned();
    p.push(".velo-part");
    p.into()
}

/// Auftrag fuer einen Download.
#[derive(Clone, Debug)]
pub struct Request {
    pub info: ProbeInfo,
    pub headers: HeaderMap,
    /// Vollstaendiger Zielpfad der Datei. Bis zum Erfolg wird nach [`part_path`] geschrieben.
    pub path: PathBuf,
    pub connections: usize,
    /// Kleinste Segmentgroesse, die noch geteilt wird.
    pub min_split: u64,
    /// Limit nur fuer diesen Download (0 = keins).
    pub limit_bps: u64,
    /// Fehlende Bereiche aus einem frueheren Checkpoint. Leer = alles geladen, es fehlt
    /// hoechstens noch das Umbenennen.
    pub resume: Option<Vec<(u64, u64)>>,
}

impl Request {
    pub fn new(info: ProbeInfo, path: impl Into<PathBuf>) -> Self {
        Self {
            info,
            headers: HeaderMap::new(),
            path: path.into(),
            connections: 8,
            min_split: 512 * 1024,
            limit_bps: 0,
            resume: None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SegView {
    pub start: u64,
    pub committed: u64,
    pub end: u64,
    pub active: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Progress {
    pub total: Option<u64>,
    /// Auf Platte geschriebene Bytes.
    pub done: u64,
    /// Insgesamt empfangene Bytes (fuer die Geschwindigkeit).
    pub received: u64,
    /// Alle Bytes vom Netz, auch verworfene (Overhead durch Teilungen/Abbrueche).
    pub wire: u64,
    pub connections: usize,
    pub segments: Vec<SegView>,
}

impl Engine {
    pub fn new(cfg: EngineConfig) -> Result<Self> {
        Ok(Self {
            client: std::sync::RwLock::new(build_client(&cfg, true)?),
            cfg: Mutex::new(cfg),
            global: Arc::new(RateLimiter::unlimited()),
            hosts: Default::default(),
            faults: Faults::default(),
        })
    }

    /// Setzt bei neuen Downloads an diesen Stellen Fehler ein (nur Tests).
    pub fn set_fault(&self, f: impl Fn(Step) -> std::io::Result<()> + Send + Sync + 'static) {
        self.faults.set(Arc::new(f));
    }

    pub fn faults(&self) -> &Faults {
        &self.faults
    }

    pub fn client(&self) -> reqwest::Client {
        self.client.read().unwrap().clone()
    }

    /// Client ohne automatische Weiterleitungen, damit Cookies unterwegs nicht verloren gehen.
    /// Gleiche Schnittstellen-Bindung und gleicher Proxy wie die Downloads.
    pub fn page_client(&self) -> Result<reqwest::Client> {
        build_client(&self.cfg.lock().unwrap(), false)
    }

    pub fn bind(&self) -> Option<std::net::IpAddr> {
        self.cfg.lock().unwrap().bind
    }

    /// Bindet alle neuen Verbindungen an eine lokale Adresse (`None` = beliebig).
    /// Gibt es die Adresse nicht, schlaegt jeder Verbindungsaufbau fehl: kein stiller
    /// Rueckfall auf die normale Leitung. Der neue Client beginnt ohne offene Verbindungen.
    pub fn set_bind(&self, ip: Option<std::net::IpAddr>) -> Result<()> {
        let mut cfg = self.cfg.lock().unwrap();
        if cfg.bind == ip {
            return Ok(());
        }
        let mut next = cfg.clone();
        next.bind = ip;
        let client = build_client(&next, true)?;
        *self.client.write().unwrap() = client;
        *cfg = next;
        Ok(())
    }

    /// Sperrt alle neuen Verbindungen und Namensabfragen bis zum naechsten
    /// [`set_bind`](Self::set_bind). Laufende Downloads muss der Aufrufer abbrechen.
    pub fn block(&self) -> Result<()> {
        self.set_bind(Some(crate::net::BLOCKED))
    }
}

fn build_client(cfg: &EngineConfig, follow: bool) -> Result<reqwest::Client> {
    {
        let mut b = reqwest::Client::builder()
            .user_agent(cfg.user_agent.clone())
            .connect_timeout(cfg.connect_timeout)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 10 {
                    return attempt.error("zu viele Weiterleitungen");
                }
                if attempt.url().scheme() != "https"
                    && attempt.previous().last().is_some_and(|url| url.scheme() == "https")
                {
                    return attempt.stop();
                }
                attempt.follow()
            }))
            .pool_max_idle_per_host(32)
            .tcp_nodelay(true);
        if !follow {
            b = b.redirect(reqwest::redirect::Policy::none());
        }
        if !cfg.http2 {
            b = b.http1_only();
        }
        if let Some(ip) = cfg.bind {
            // Auch kein Proxy aus Umgebungsvariablen: er stuende ausserhalb des VPN
            b = b.no_proxy().local_address(ip).dns_resolver(Arc::new(crate::net::BoundDns(ip)));
        } else if let Some(p) = &cfg.proxy {
            b = b.proxy(reqwest::Proxy::all(p)?);
        }
        Ok(b.build()?)
    }
}

impl Engine {
    /// Globales Limit ueber alle Downloads.
    pub fn global_limiter(&self) -> &Arc<RateLimiter> {
        &self.global
    }

    pub async fn probe(&self, url: &str, headers: &HeaderMap) -> Result<ProbeInfo> {
        let wait = self.cfg.lock().unwrap().read_timeout;
        let client = self.client();
        // Belegt Velo den Server selbst, meldet sich die Anfrage dort wie ein Download an: Dann
        // geben die anderen einen Platz ab.
        let mut guest: Option<Member> = None;
        let begun = std::time::Instant::now();
        // Seit der ersten Ablehnung, bei der Velo selbst Plaetze belegte
        let mut crowd: Option<(String, u64)> = None;
        let mut fails = 0;
        loop {
            let ask = probe::ask(&client, url, headers);
            let resp = tokio::time::timeout(wait, ask).await.map_err(|_| Error::Timeout)??;
            let refusal = match probe::read(&resp) {
                Err(Error::Throttled(r)) => r,
                r => {
                    if r.is_ok() {
                        self.host(resp.url()).lock().unwrap().answered_at = Some(std::time::Instant::now());
                    }
                    if let Some(guest) = guest.filter(|_| r.is_ok()) {
                        guest.answered();
                        tokio::spawn(async move {
                            tokio::time::sleep(KEEP_PLACE).await;
                            drop(guest);
                        });
                    }
                    return r;
                }
            };
            fails += 1;
            // Nach einer Weiterleitung zaehlt der Server, der wirklich abgelehnt hat
            let host = self.host(resp.url());
            let name = resp.url().host_str().unwrap_or_default().to_string();
            drop(resp);
            let ours = || {
                let h = host.lock().unwrap();
                h.is_loading() || h.answered_at.is_some_and(|t| t >= begun)
            };
            if fails == 1 && !ours() {
                // Vielleicht bekam eine andere Anfrage den Platz, und ihre Antwort kommt etwas spaeter
                tokio::time::sleep(FIRST_ANSWER).await;
            }
            let is_ours = ours();
            let (gives, freed) = {
                let mut h = host.lock().unwrap();
                if is_ours {
                    crowd.get_or_insert((name, h.left));
                    h.refused_at = Some(std::time::Instant::now());
                }
                // Machen sie schon fuer eine andere Anfrage Platz, reicht er vielleicht auch fuer diese.
                // Nennt der Server selbst eine Zeit, liegt es nicht an eben beendeten Verbindungen
                let freed = refusal.retry_after.is_none() && h.just_freed();
                (h.can_give() || h.has_guests(), freed)
            };
            let long = fails >= TRANSIENT_THROTTLES && refusal.retry_after.is_some_and(|s| s > MAX_PAUSE.as_secs());
            if fails > PROBE_RETRIES || long || !gives && !freed && guest.is_none() {
                return Err(match crowd {
                    Some((host, left)) => Error::Crowded(Crowd { refusal, host, left }),
                    None => Error::Throttled(refusal),
                });
            }
            if gives {
                guest.get_or_insert_with(|| Member::guest(&host));
            }
            if let Some(guest) = &guest {
                guest.refuse(fails >= TRANSIENT_THROTTLES, self.cfg.lock().unwrap().relearn);
            }
            tokio::time::sleep(backoff(fails)).await;
        }
    }

    fn host(&self, url: &url::Url) -> SharedHost {
        let name = url.host_str().unwrap_or_default().to_string();
        self.hosts.lock().unwrap().entry(name).or_default().clone()
    }

    /// Liegt auf dem Server noch die Datei, von der zu `path` schon alles ausser `missing` geladen
    /// ist? Sagen das die Kennungen nicht sicher, wird ein kleiner Teil des Inhalts verglichen.
    /// `false` auch im Zweifel: lieber neu laden als zwei Fassungen mischen.
    pub async fn same_file(
        &self,
        new: &ProbeInfo,
        old: &ProbeInfo,
        headers: &HeaderMap,
        path: &Path,
        missing: &[(u64, u64)],
    ) -> Result<bool> {
        let (true, true, Some(total)) = (new.ranges, new.size == old.size, new.size) else { return Ok(false) };
        let (new_version, old_version) = (Version::from(new), Version::from(old));
        if new_version.agrees(&old_version) == Some(true) {
            return Ok(true);
        }
        let part = part_path(path);
        let client = self.client();
        let compare = Compare {
            client: &client,
            url: &new.final_url,
            headers,
            file: Arc::new(File::open(if part.exists() { &part } else { path })?),
            total,
            timeout: self.cfg.lock().unwrap().read_timeout,
            cancel: &CancellationToken::new(),
        };
        let r = compare.run(&loaded(total, missing), &[old_version], &new_version, &mut Vec::new()).await?;
        Ok(r == Content::Same)
    }

    /// So viele Downloads von diesem Server sind schon zu Ende, egal wie.
    pub fn left(&self, host: &str) -> u64 {
        self.hosts.lock().unwrap().get(host).map_or(0, |h| h.lock().unwrap().left)
    }

    /// Lehnte dieser Server innerhalb von `time` eine Anfrage ab, waehrend Velo dort selbst lud?
    pub fn refused_within(&self, host: &str, time: Duration) -> bool {
        self.hosts.lock().unwrap().get(host).is_some_and(|h| h.lock().unwrap().refused_at.is_some_and(|t| t.elapsed() < time))
    }

    /// Kam dort eben erst ein Download dazu und wartet noch auf seine erste Antwort?
    pub fn is_connecting(&self, host: &str) -> bool {
        self.hosts.lock().unwrap().get(host).is_some_and(|h| h.lock().unwrap().is_connecting())
    }

    pub fn learned_limit(&self, host: &str) -> Option<usize> {
        self.hosts.lock().unwrap().get(host)?.lock().unwrap().limit()
    }

    /// Startet den Download im Hintergrund.
    pub fn start(&self, req: Request) -> Result<Download> {
        let info = &req.info;
        let ranged = info.ranges && info.size.is_some_and(|s| s > 0);
        let total = info.size;

        if let Some(dir) = req.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let part = part_path(&req.path);
        let full = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && total.is_some_and(|t| t > 0 && t == m.len()));
        if req.resume.is_some() && !part.exists() && full(&req.path) {
            // Stand aus 0.3.2, das direkt ins Ziel schrieb. Der Name bleibt durch einen leeren
            // Platzhalter belegt.
            std::fs::rename(&req.path, &part)?;
            let _ = OpenOptions::new().write(true).create_new(true).open(&req.path);
        }
        let complete = full(&part) && req.resume.as_ref().is_some_and(|rem| rem.iter().all(|(a, b)| a >= b));
        let file = OpenOptions::new().create(true).write(true).read(true).truncate(false).open(&part)?;

        if ranged {
            mark_sparse(&file);
        }
        let plan = if ranged {
            let size = total.unwrap();
            match &req.resume {
                Some(rem) if file.metadata()?.len() == size && valid(rem, size) => Plan::from_remaining(size, rem),
                _ => {
                    file.set_len(0)?;
                    file.set_len(size)?;
                    Plan::new(size)
                }
            }
        } else {
            if !complete {
                file.set_len(0)?;
            }
            Plan::new(0)
        };

        let host = url::Url::parse(&info.final_url).map(|u| self.host(&u)).unwrap_or_default();
        let member = Member::new(&host, if ranged { req.connections.clamp(1, 32) } else { 1 });

        let if_range = info.validator().and_then(|v| HeaderValue::from_str(&v).ok());
        let (read_timeout, relearn) = {
            let cfg = self.cfg.lock().unwrap();
            (cfg.read_timeout, cfg.relearn)
        };
        let sh = Arc::new(Shared {
            client: self.client(),
            url: info.final_url.clone(),
            headers: req.headers.clone(),
            if_range,
            strict: AtomicBool::new(true),
            known: Mutex::new(Known { versions: vec![info.into()], checks: 0 }),
            comparing: Default::default(),
            plan: Mutex::new(plan),
            file: Arc::new(file),
            total,
            page: probe::is_page(info.content_type.as_deref()),
            ranged,
            min_split: req.min_split,
            read_timeout,
            received: AtomicU64::new(0),
            wire: AtomicU64::new(0),
            single_done: AtomicU64::new(if complete { total.unwrap_or(0) } else { 0 }),
            crew: Default::default(),
            accepted: AtomicUsize::new(0),
            fatal: Mutex::new(None),
            cancel: CancellationToken::new(),
            limiter: RateLimiter::new(req.limit_bps),
            global: self.global.clone(),
            host,
            member: member.id,
            relearn,
            fault: self.faults.get(),
        });

        let task = {
            let sh = sh.clone();
            let target = req.path;
            tokio::spawn(async move {
                if !complete {
                    // Nach Abbruch oder Fehler nicht syncen: den Stand sichert `checkpoint`
                    if sh.ranged { run_ranged(sh.clone()).await } else { run_single(sh.clone()).await }?;
                }
                drop(member);
                // Alles auf die Platte, erst dann bekommt die Datei ihren Namen. Ein Abbruch
                // zaehlt ab hier nicht mehr.
                let size = sh.total.unwrap_or_else(|| sh.single_done.load(Ordering::Relaxed));
                tokio::task::spawn_blocking(move || {
                    sh.fault(Step::Sync).and_then(|()| sh.file.sync_all()).map_err(Error::Sync)?;
                    if sh.file.metadata()?.len() != size {
                        return Err(Error::WrongSize);
                    }
                    unmark_sparse(&sh.file);
                    crate::zone::write(&part, crate::zone::INTERNET);
                    sh.fault(Step::Publish)?;
                    publish(&part, &target)?;
                    Ok(sh.fault(Step::Published)?)
                })
                .await
                .map_err(std::io::Error::other)?
            })
        };
        Ok(Download { sh, task })
    }
}

/// Aufsteigend, ohne Ueberschneidung, innerhalb der Datei. Sonst blieben Luecken.
fn valid(missing: &[(u64, u64)], size: u64) -> bool {
    let mut pos = 0;
    missing.iter().all(|&(a, b)| {
        let ok = pos <= a && a <= b && b <= size;
        pos = b;
        ok
    })
}

/// Gibt der fertigen Teildatei ihren richtigen Namen. Virenscanner halten Dateien gern kurz
/// fest, darum mehrere Versuche. Klappt es nicht, bleibt die Teildatei liegen.
fn publish(part: &Path, target: &Path) -> std::io::Result<()> {
    for _ in 0..20 {
        match std::fs::rename(part, target) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(100)),
            r => return r,
        }
    }
    std::fs::rename(part, target)
}

/// Kennungen, unter denen der Server nachweislich unsere Fassung liefert.
struct Known {
    versions: Vec<Version>,
    /// Vergleiche des Inhalts, alle passten
    checks: u32,
}

struct Shared {
    client: reqwest::Client,
    url: String,
    headers: HeaderMap,
    if_range: Option<HeaderValue>,
    /// `if_range` mitschicken. Nicht mehr, sobald der Server darauf trotz gleicher Groesse
    /// alles schickt: Dann vergleicht Velo die Kennungen der Antworten selbst.
    strict: AtomicBool,
    known: Mutex<Known>,
    /// Immer nur eine Verbindung vergleicht den Inhalt
    comparing: tokio::sync::Mutex<()>,
    plan: Mutex<Plan>,
    file: Arc<File>,
    total: Option<u64>,
    /// Die Datei ist selbst eine Webseite
    page: bool,
    ranged: bool,
    min_split: u64,
    read_timeout: Duration,
    received: AtomicU64,
    wire: AtomicU64,
    single_done: AtomicU64,
    crew: Arc<Crew>,
    /// Verbindungen, die der Server gerade angenommen hat (206 erhalten, Antwort laeuft).
    accepted: AtomicUsize,
    /// Daran aendert ein neuer Versuch nichts: andere Datei, volle Platte
    fatal: Mutex<Option<Error>>,
    cancel: CancellationToken,
    limiter: RateLimiter,
    global: Arc<RateLimiter>,
    host: SharedHost,
    /// Nummer dieses Downloads bei `host`
    member: u64,
    relearn: Duration,
    fault: Option<Fault>,
}

impl Known {
    fn fits(&self, v: &Version) -> bool {
        self.versions.iter().any(|k| k.agrees(v) != Some(false) || self.checks >= MAX_CHECKS && k.date == v.date)
            || self.checks >= 2 * MAX_CHECKS
    }
}

impl Shared {
    fn fault(&self, step: Step) -> std::io::Result<()> {
        self.fault.as_ref().map_or(Ok(()), |f| f(step))
    }

    /// So viele Verbindungen stehen diesem Download beim Server gerade zu.
    fn share(&self) -> usize {
        self.host.lock().unwrap().share(self.member)
    }

    async fn write(self: &Arc<Self>, off: u64, data: Vec<u8>) -> std::io::Result<()> {
        let sh = self.clone();
        tokio::task::spawn_blocking(move || {
            sh.fault(Step::Write(data.len()))?;
            write_all_at(&sh.file, &data, off)
        })
        .await
        .map_err(std::io::Error::other)?
    }

    /// Wartet hoechstens `read_timeout` auf den Antwortkopf.
    async fn send(&self, rq: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(Error::Cancelled),
            r = tokio::time::timeout(self.read_timeout, rq.send()) => Ok(r.map_err(|_| Error::Timeout)??),
        }
    }

    /// Nimmt eine Antwort an, wenn sie zur bisherigen Fassung gehoert.
    fn accept(self: &Arc<Self>, v: &Version) -> Option<SlotGuard> {
        let mut known = self.known.lock().unwrap();
        if !known.fits(v) {
            if self.accepted.load(Ordering::SeqCst) > 0 || self.plan.lock().unwrap().done_bytes() > 0 {
                return None;
            }
            // Noch nichts geladen und nichts unterwegs: Dann gilt eben diese Fassung
            known.versions = vec![v.clone()];
        }
        Some(SlotGuard::new(self))
    }

    /// Eine Antwort nennt vielleicht eine fremde Kennung. Anderer Knoten oder andere Datei? Das
    /// zeigt der Inhalt. `false`: Es ist noch nichts geschrieben, was sich vergleichen liesse.
    async fn check(&self, v: &Version) -> Result<bool> {
        let _one = self.comparing.lock().await;
        let versions = {
            let known = self.known.lock().unwrap();
            if known.fits(v) {
                return Ok(true);
            }
            known.versions.clone()
        };
        let Some(total) = self.total else { return Ok(false) };
        let missing = self.plan.lock().unwrap().remaining();
        let compare = Compare {
            client: &self.client,
            url: &self.url,
            headers: &self.headers,
            file: self.file.clone(),
            total,
            timeout: self.read_timeout,
            cancel: &self.cancel,
        };
        let mut seen = Vec::new();
        match compare.run(&loaded(total, &missing), &versions, v, &mut seen).await? {
            // Nur leere Stellen: Dann genuegt, dass die Kennungen nicht fuer eine neue Fassung
            // sprechen. Sonst kaeme eine leere Datei von einem CDN nie an.
            Content::Same | Content::Blank => {
                let mut known = self.known.lock().unwrap();
                known.checks += 1;
                known.versions.append(&mut seen);
                Ok(true)
            }
            Content::Other => Err(Error::Changed),
            Content::Nothing => Ok(false),
        }
    }

    /// Wartet im Tempolimit, beim Abbruch nicht laenger. Die schon empfangenen Daten darf
    /// der Aufrufer in jedem Fall behalten.
    async fn throttle(&self, n: u64) {
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => {}
            _ = async { self.limiter.acquire(n).await; self.global.acquire(n).await } => {}
        }
    }
}

/// Fehlende Bereiche, geschriebene Bytes, Datei zum Syncen.
pub type CheckpointParts = (Vec<(u64, u64)>, u64, Arc<File>);

pub struct Download {
    sh: Arc<Shared>,
    task: tokio::task::JoinHandle<Result<()>>,
}

impl Download {
    pub fn progress(&self) -> Progress {
        self.progress_with(true)
    }

    /// Wie [`progress`](Self::progress); ohne `segments` bleibt die Liste leer und wird gar
    /// nicht erst kopiert (kann bei grossen Dateien Hunderte Eintraege haben).
    pub fn progress_with(&self, segments: bool) -> Progress {
        let sh = &self.sh;
        let (done, segments) = if sh.ranged {
            let p = sh.plan.lock().unwrap();
            let segs = p
                .segments()
                .iter()
                .filter(|_| segments)
                .map(|s| SegView { start: s.start, committed: s.committed, end: s.end, active: s.assigned })
                .collect();
            (p.done_bytes(), segs)
        } else {
            (sh.single_done.load(Ordering::Relaxed), Vec::new())
        };
        Progress {
            total: sh.total,
            done,
            received: sh.received.load(Ordering::Relaxed),
            wire: sh.wire.load(Ordering::Relaxed),
            connections: sh.crew.active(),
            segments,
        }
    }

    /// Macht ein neuer Versuch dort weiter, wo dieser endet?
    pub fn can_resume(&self) -> bool {
        self.sh.ranged
    }

    /// Fehlende Bereiche, garantiert konsistent mit den Daten auf der Platte.
    /// `None`, wenn der Server kein Fortsetzen erlaubt.
    pub async fn checkpoint(&self) -> Result<Option<Vec<(u64, u64)>>> {
        if !self.sh.ranged {
            return Ok(None);
        }
        // Erst den Stand lesen, dann syncen: alles, was im Stand als geschrieben gilt,
        // wurde vor dem Lesen geschrieben und ist nach dem Sync sicher.
        let rem = self.sh.plan.lock().unwrap().remaining();
        let f = self.sh.file.clone();
        tokio::task::spawn_blocking(move || f.sync_data()).await.map_err(std::io::Error::other)??;
        Ok(Some(rem))
    }

    /// Wie [`checkpoint`](Self::checkpoint), aber ohne await: liefert den Stand und die
    /// Datei, die der Aufrufer danach selbst syncen muss (z. B. in `spawn_blocking`).
    pub fn checkpoint_parts(&self) -> Option<CheckpointParts> {
        if !self.sh.ranged {
            return None;
        }
        let p = self.sh.plan.lock().unwrap();
        Some((p.remaining(), p.done_bytes(), self.sh.file.clone()))
    }

    /// Ergebnis, falls der Download schon beendet ist (blockiert nie).
    pub fn try_result(&mut self) -> Option<Result<()>> {
        use futures_util::FutureExt;
        if !self.task.is_finished() {
            return None;
        }
        (&mut self.task)
            .now_or_never()
            .map(|r| r.map_err(|e| Error::Io(std::io::Error::other(e))).and_then(|x| x))
    }

    pub fn cancel(&self) {
        self.sh.cancel.cancel();
    }

    pub fn set_limit(&self, bps: u64) {
        self.sh.limiter.set_rate(bps);
    }

    /// Hoechste Zahl gleichzeitig aktiver Verbindungen.
    pub fn peak_connections(&self) -> usize {
        self.sh.crew.peak()
    }

    pub fn is_finished(&self) -> bool {
        self.task.is_finished()
    }

    pub async fn wait(mut self) -> Result<()> {
        (&mut self.task).await.map_err(|e| Error::Io(std::io::Error::other(e)))?
    }
}

/// Wer den Handle wegwirft, stoppt den Download (keine verwaisten Schreibvorgaenge).
impl Drop for Download {
    fn drop(&mut self) {
        self.sh.cancel.cancel();
    }
}

/// Belegt einen Server-Platz, solange eine angenommene Antwort laeuft.
struct SlotGuard(Arc<Shared>);
impl SlotGuard {
    fn new(sh: &Arc<Shared>) -> Self {
        sh.accepted.fetch_add(1, Ordering::SeqCst);
        sh.host.lock().unwrap().accept(sh.member, sh.relearn);
        Self(sh.clone())
    }
}
impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.0.accepted.fetch_sub(1, Ordering::SeqCst);
        self.0.host.lock().unwrap().release(self.0.member);
    }
}

async fn run_ranged(sh: Arc<Shared>) -> Result<()> {
    let mut set = JoinSet::new();
    for _ in 0..sh.share() {
        set.spawn(worker(sh.clone()));
    }
    let mut last_err = None;
    let mut refill = tokio::time::interval(REFILL_EVERY);
    refill.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    refill.reset();
    loop {
        tokio::select! {
            r = set.join_next() => match r {
                Some(Ok(Ok(()))) => {}
                Some(Ok(Err(e))) => last_err = Some(e),
                Some(Err(e)) => last_err = Some(Error::Io(std::io::Error::other(e))),
                // Die letzte Verbindung gab ihr Stueck ab, als die anderen gerade gingen
                None if last_err.is_none() && !sh.cancel.is_cancelled() && !sh.plan.lock().unwrap().is_complete() => {
                    set.spawn(worker(sh.clone()));
                }
                None => break,
            },
            // Plaetze sind frei geworden, oder das Limit ist alt genug fuer einen Versuch. Nur
            // solange der Server diesen Download bedient, sonst kaemen bloss mehr Ablehnungen.
            _ = refill.tick() => {
                if last_err.is_none() && !sh.cancel.is_cancelled() && sh.accepted.load(Ordering::SeqCst) > 0 {
                    for _ in set.len()..sh.share() {
                        set.spawn(worker(sh.clone()));
                    }
                }
            }
        }
    }
    // Zuerst: Ist alles da, kommt ein Abbruch zu spaet
    if sh.plan.lock().unwrap().is_complete() {
        return Ok(());
    }
    if let Some(e) = sh.fatal.lock().unwrap().take() {
        return Err(e);
    }
    if sh.cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    Err(last_err.unwrap_or(Error::Incomplete))
}

pub(crate) fn backoff(fails: u32) -> Duration {
    let base = 300u64.saturating_mul(1 << fails.min(6)).min(MAX_PAUSE.as_millis() as u64);
    Duration::from_millis(base / 2 + fastrand::u64(0..=base / 2))
}

/// Pause vor dem naechsten Versuch, `None`: aufgeben. Eine kurze Absage beim Segmentwechsel ist
/// normal, erst danach zaehlt die genannte Wartezeit. Eine lange wartet der Aufrufer ab.
fn pause(fails: u32, e: &Error) -> Option<Duration> {
    let named = e.refusal().and_then(|r| r.retry_after).filter(|_| fails >= TRANSIENT_THROTTLES);
    let named = Duration::from_secs(named.unwrap_or(0));
    let tries = if e.is_expired() { EXPIRED_RETRIES } else { MAX_RETRIES };
    (fails <= tries && named <= MAX_PAUSE).then(|| backoff(fails).max(named))
}

async fn worker(sh: Arc<Shared>) -> Result<()> {
    let mut hand = Hand::new(&sh.crew);
    let mut fails = 0u32;
    // Hat diese Verbindung schon Daten geliefert, ist ein einzelnes 429 meist nur der Server,
    // der die eben beendete Antwort noch mitzaehlt. Erst eine Serie senkt das Limit.
    let mut had_success = false;
    let mut throttle_streak = 0u32;
    loop {
        if sh.cancel.is_cancelled() || hand.leave(sh.share()) {
            return Ok(());
        }
        let job = sh.plan.lock().unwrap().next_job(sh.min_split);
        let Some(job) = job else { return Ok(()) };
        match fetch(&sh, job, &hand).await {
            Ok(()) => {
                sh.plan.lock().unwrap().finish(job.id);
                hand.set_failing(false);
                fails = 0;
                had_success = true;
                throttle_streak = 0;
            }
            Err(Error::Cancelled) => {
                sh.plan.lock().unwrap().release(job.id);
                return Ok(());
            }
            // Antwort war kuerzer als verlangt, hat aber etwas gebracht: gleich weiter
            Err(Error::Incomplete) => {
                sh.plan.lock().unwrap().release(job.id);
                hand.set_failing(false);
                fails = 0;
                had_success = true;
                throttle_streak = 0;
            }
            Err(e) => {
                let progress = {
                    let mut p = sh.plan.lock().unwrap();
                    p.release(job.id);
                    p.committed(job.id) > job.from
                };
                if matches!(e, Error::Changed | Error::DiskFull) {
                    sh.fatal.lock().unwrap().get_or_insert(e);
                    sh.cancel.cancel();
                    return Ok(());
                }
                hand.set_failing(true);
                if progress {
                    // Es geht voran, auch wenn der Server jede Antwort nach einer Weile abreisst
                    fails = 0;
                    had_success = true;
                }
                if e.is_throttle() {
                    throttle_streak += 1;
                } else {
                    throttle_streak = 0;
                }
                if e.is_throttle() && !(had_success && throttle_streak < TRANSIENT_THROTTLES) {
                    let served = sh.host.lock().unwrap().served(sh.member);
                    if !served {
                        // Vielleicht kommt nur die Zusage an eine andere Verbindung etwas spaeter
                        tokio::select! {
                            _ = sh.cancel.cancelled() => return Ok(()),
                            _ = tokio::time::sleep(FIRST_ANSWER) => {}
                        }
                    }
                    let firm = throttle_streak >= FIRM_THROTTLES;
                    let allowed = sh.host.lock().unwrap().refuse(sh.member, firm, sh.relearn);
                    if hand.leave(allowed) {
                        return Ok(()); // diese Verbindung gibt auf, die anderen uebernehmen
                    }
                }
                fails += 1;
                let Some(pause) = pause(fails, &e) else { return Err(e) };
                tokio::select! {
                    _ = sh.cancel.cancelled() => return Ok(()),
                    _ = tokio::time::sleep(pause) => {}
                }
            }
        }
    }
}

#[cfg(windows)]
fn write_all_at(f: &File, mut buf: &[u8], mut off: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_write(buf, off)?;
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        off += n as u64;
    }
    Ok(())
}

/// Windows fuellt sonst alles vor einer weit hinten geschriebenen Stelle mit Nullen: Sekunden
/// bis Minuten volle Last, in denen sich der Prozess nicht beenden laesst. Kennt das Laufwerk
/// das nicht (FAT), bleibt es beim alten Verhalten.
pub fn mark_sparse(f: &File) {
    set_sparse(f, true);
}

/// Fuer vollstaendige Dateien: Windows bindet markierte ISO-Dateien nicht ein. Scheitert es,
/// bleibt nur die Markierung stehen, der Inhalt stimmt trotzdem.
pub fn unmark_sparse(f: &File) {
    set_sparse(f, false);
}

#[cfg(windows)]
fn set_sparse(f: &File, on: bool) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::{
        IO::DeviceIoControl,
        Ioctl::{FILE_SET_SPARSE_BUFFER, FSCTL_SET_SPARSE},
    };
    let (input, mut n) = (FILE_SET_SPARSE_BUFFER { SetSparse: on }, 0);
    let len = size_of_val(&input) as u32;
    // SAFETY: gueltiger Handle, `input` lebt bis nach dem Aufruf und ist `len` Bytes gross
    unsafe {
        DeviceIoControl(f.as_raw_handle(), FSCTL_SET_SPARSE, (&raw const input).cast(), len, std::ptr::null_mut(), 0, &mut n, std::ptr::null_mut());
    }
}

#[cfg(not(windows))]
fn set_sparse(_: &File, _: bool) {}

#[cfg(unix)]
fn write_all_at(f: &File, buf: &[u8], off: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    f.write_all_at(buf, off)
}

/// Laedt einen Auftrag. Bei Fehlern wird der bereits empfangene Puffer noch geschrieben,
/// damit kein Fortschritt verloren geht.
async fn fetch(sh: &Arc<Shared>, job: Job, hand: &Hand) -> Result<()> {
    let (resp, _slot) = loop {
        let mut rq = sh
            .client
            .get(&sh.url)
            .headers(sh.headers.clone())
            .header(header::RANGE, format!("bytes={}-{}", job.from, job.end - 1));
        let if_range = sh.if_range.as_ref().filter(|_| sh.strict.load(Ordering::Relaxed));
        if let Some(v) = if_range {
            rq = rq.header(header::IF_RANGE, v.clone());
        }
        let resp = sh.send(rq).await?;
        let (start, total) = content_range(resp.headers());
        let version = Version::from(resp.headers());
        let kind = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok());
        match resp.status().as_u16() {
            200 if !sh.page && probe::is_page(kind) => return Err(Error::Page),
            206 | 416 if total.is_some() && total != sh.total => return Err(Error::Changed),
            206 if start == Some(job.from) => {}
            200 if if_range.is_some() => {
                if resp.content_length().is_some_and(|n| Some(n) != sh.total) {
                    return Err(Error::Changed);
                }
                sh.strict.store(false, Ordering::Relaxed);
                drop(resp);
                sh.check(&version).await?;
                continue;
            }
            200 | 206 => return Err(Error::RangeMismatch),
            _ => return Err(Error::refused(&resp)),
        }
        if let Some(slot) = sh.accept(&version) {
            break (resp, slot);
        }
        drop(resp); // gibt den Platz beim Server frei
        if !sh.check(&version).await? {
            return Err(Error::RangeMismatch); // gleich noch einmal
        }
    };

    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::with_capacity(BUF);
    let mut buf_off = job.from;
    let mut cursor = job.from;
    let mut last_flush = tokio::time::Instant::now();

    let res: Result<()> = loop {
        let next = tokio::select! {
            biased;
            _ = sh.cancel.cancelled() => break Err(Error::Cancelled),
            n = tokio::time::timeout(sh.read_timeout, stream.next()) => n,
        };
        let chunk = match next {
            Err(_) => break Err(Error::Timeout),
            Ok(None) => break Ok(()),
            Ok(Some(Err(e))) => break Err(e.into()),
            Ok(Some(Ok(c))) => c,
        };
        let n = chunk.len() as u64;
        sh.wire.fetch_add(n, Ordering::Relaxed);
        sh.throttle(n).await;
        let (take, end) = {
            let mut p = sh.plan.lock().unwrap();
            let t = p.receive(job.id, n);
            (t, p.end_of(job.id))
        };
        buf.extend_from_slice(&chunk[..take as usize]);
        cursor += take;
        sh.received.fetch_add(take, Ordering::Relaxed);
        let at_end = cursor >= end;
        if buf.len() >= BUF || at_end || (!buf.is_empty() && last_flush.elapsed() >= FLUSH_EVERY) {
            last_flush = tokio::time::Instant::now();
            let data = std::mem::replace(&mut buf, Vec::with_capacity(BUF));
            if let Err(e) = sh.write(buf_off, data).await {
                break Err(e.into());
            }
            sh.plan.lock().unwrap().commit(job.id, cursor);
            buf_off = cursor;
            // Ein anderer Download braucht den Platz: Das Stueck bleibt liegen, wer frei ist,
            // laedt es weiter
            let allowed = sh.share();
            if sh.accepted.load(Ordering::SeqCst) > allowed && hand.too_many(allowed) {
                break Ok(());
            }
        }
        if at_end {
            break Ok(());
        }
    };

    if !buf.is_empty() {
        sh.write(buf_off, buf).await?;
        sh.plan.lock().unwrap().commit(job.id, cursor);
    }
    res?;
    if cursor < sh.plan.lock().unwrap().end_of(job.id) {
        return Err(if cursor > job.from { Error::Incomplete } else { Error::RangeMismatch });
    }
    Ok(())
}

/// Server ohne Range-Support (oder unbekannte Groesse): eine Verbindung, bei Fehler von vorn.
async fn run_single(sh: Arc<Shared>) -> Result<()> {
    let _g = Hand::new(&sh.crew);
    let mut fails = 0u32;
    let mut short = None;
    loop {
        match single_attempt(&sh).await {
            Ok(()) => return Ok(()),
            Err(e @ (Error::Cancelled | Error::Changed | Error::WrongSize | Error::DiskFull)) => return Err(e),
            Err(e) => {
                // Zweimal sauber beendet und beide Male gleich viel zu wenig: kein Netzfehler
                let got = matches!(e, Error::Incomplete).then(|| sh.single_done.load(Ordering::Relaxed));
                if got.is_some() && got == std::mem::replace(&mut short, got) {
                    return Err(Error::WrongSize);
                }
                fails += 1;
                let Some(pause) = pause(fails, &e) else { return Err(e) };
                tokio::select! {
                    _ = sh.cancel.cancelled() => return Err(Error::Cancelled),
                    _ = tokio::time::sleep(pause) => {}
                }
            }
        }
    }
}

async fn single_attempt(sh: &Arc<Shared>) -> Result<()> {
    sh.file.set_len(0)?;
    sh.single_done.store(0, Ordering::Relaxed);
    let resp = sh.send(sh.client.get(&sh.url).headers(sh.headers.clone())).await?;
    if !resp.status().is_success() {
        return Err(Error::refused(&resp));
    }
    if !sh.page && probe::is_page(resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok())) {
        return Err(Error::Page);
    }
    if resp.content_length().zip(sh.total).is_some_and(|(now, then)| now != then) {
        return Err(Error::Changed);
    }
    let _slot = SlotGuard::new(sh);
    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::with_capacity(BUF);
    let mut off = 0u64;
    loop {
        // Alle Bytes da, nur das Ende der Antwort fehlt: weder Abbruch noch Fehler schaden noch
        let all = sh.total.is_some_and(|t| off + buf.len() as u64 == t);
        let next = tokio::select! {
            biased;
            _ = sh.cancel.cancelled() => if all { break } else { return Err(Error::Cancelled) },
            n = tokio::time::timeout(sh.read_timeout, stream.next()) => n,
        };
        let chunk = match next {
            Err(_) | Ok(Some(Err(_))) if all => break,
            Err(_) => return Err(Error::Timeout),
            Ok(None) => break,
            Ok(Some(c)) => c?,
        };
        let n = chunk.len() as u64;
        if sh.total.is_some_and(|t| off + buf.len() as u64 + n > t) {
            sh.single_done.store(0, Ordering::Relaxed); // gilt sonst womoeglich als vollstaendig
            return Err(Error::WrongSize);
        }
        sh.wire.fetch_add(n, Ordering::Relaxed);
        sh.throttle(n).await;
        sh.received.fetch_add(n, Ordering::Relaxed);
        buf.extend_from_slice(&chunk);
        if buf.len() >= BUF {
            let len = buf.len() as u64;
            sh.write(off, std::mem::replace(&mut buf, Vec::with_capacity(BUF))).await?;
            off += len;
            sh.single_done.store(off, Ordering::Relaxed);
        }
    }
    let len = buf.len() as u64;
    if len > 0 {
        sh.write(off, buf).await?;
        off += len;
    }
    sh.single_done.store(off, Ordering::Relaxed);
    if sh.total.is_some_and(|t| off != t) {
        return Err(Error::Incomplete);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Refusal;

    #[test]
    fn genannte_wartezeit_kurz_abwarten_lang_abgeben() {
        let e = |retry_after| Error::Throttled(Refusal { status: 429, retry_after });
        // Beim Segmentwechsel sind zwei Absagen normal
        assert!(pause(1, &e(Some(3600))).unwrap() < Duration::from_secs(1));
        assert!(pause(TRANSIENT_THROTTLES, &e(Some(10))).unwrap() >= Duration::from_secs(10));
        assert_eq!(pause(TRANSIENT_THROTTLES, &e(Some(3600))), None);
        assert!(pause(MAX_RETRIES, &e(None)).is_some());
        assert_eq!(pause(MAX_RETRIES + 1, &e(None)), None);
    }
}
