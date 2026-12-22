//! Lokaler HTTP-Testserver fuer die Engine-Tests.
//!
//! Liefert eine deterministische Datei unter `/file` (Inhalt per [`byte_at`] berechenbar)
//! und kann Range-Support, Drosselung pro Verbindung, Verbindungsabbrueche,
//! ein Verbindungslimit (503) und Redirects simulieren.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, Response, StatusCode, Uri, header};
use axum::routing::get;
use axum::serve::ListenerExt;
use bytes::Bytes;
use sha2::{Digest, Sha256};

/// Stoerung einer einzelnen Antwort, siehe [`Config::faults`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    None,
    /// Verbindung reisst nach so vielen Bytes ab
    Drop(u64),
    /// Nach so vielen Bytes kommt nichts mehr, die Verbindung bleibt offen
    Hang(u64),
    /// Statt der Datei nur dieser Status, etwa 429 oder 503
    Status(u16),
    /// Gedrosselt auf so viele Bytes/s
    Slow(u64),
    /// Ohne Laengenangabe, und der Rumpf ist um so viele Bytes laenger oder kuerzer als verlangt
    Length(i64),
}

/// Verhalten des Servers.
#[derive(Clone, Debug)]
pub struct Config {
    /// Stoerungen, reihum: Anfrage `n` bekommt `faults[n % len]`. Die Ein-Byte-Abfrage vor dem
    /// Laden zaehlt mit, nur `Status` wirkt auch auf sie.
    pub faults: Vec<Fault>,
    /// `Retry-After` bei [`Fault::Status`] und bei zu vielen Verbindungen
    pub retry_after: Option<String>,
    pub size: u64,
    /// Beantwortet `Range`-Header mit 206.
    pub ranges: bool,
    /// Drosselung pro Verbindung in Bytes/s.
    pub throttle_bps: Option<u64>,
    /// So lange braucht jede Antwort bis zu ihrem Anfang
    pub latency: Duration,
    /// Mehr gleichzeitige Verbindungen werden mit 503 abgelehnt.
    pub max_conns: Option<usize>,
    /// Dasselbe pro Adresse samt Query (`/file?a`, `/file?b`): Server, die pro Datei begrenzen
    pub max_per_file: Option<usize>,
    /// Wie echte Server (z. B. Hetzner): ein Platz wird erst so lange nach dem Ende
    /// einer Antwort wieder frei.
    pub release_delay: Option<std::time::Duration>,
    /// Die naechsten `drops` Antworten brechen nach `drop_after` Bytes ab.
    pub drop_after: u64,
    pub drops: u32,
    /// Leer: Server nennt keinen ETag
    pub etag: String,
    /// Leer: Server nennt kein Datum
    pub last_modified: String,
    /// Mehrere Knoten eines CDN: Jede Antwort kommt vom naechsten, mit dessen ETag und Datum.
    pub nodes: Vec<(String, String)>,
    /// Andere Fassung der Datei: gleiche Laenge, anderer Inhalt
    pub version: u8,
    /// Nur in diesen Bereichen ist der Inhalt anders, etwa einzelne Bloecke eines Abbilds
    pub patches: Vec<(u64, u64)>,
    /// Hier stehen nur Nullen, in jeder Fassung
    pub zeros: Vec<(u64, u64)>,
    /// So viele Bytes mehr oder weniger als angekuendigt kommen im Rumpf an
    pub surplus: i64,
    /// Teilantworten sind hoechstens so lang, auch wenn mehr verlangt war
    pub max_part: Option<u64>,
    /// Setzt `Content-Disposition` mit diesem Namen (UTF-8, RFC 5987).
    pub filename: Option<String>,
    /// Nur mit genau diesem `Cookie`-Header, sonst 403 (wie Seiten mit Login).
    pub require_cookie: Option<String>,
    /// Ein Link (`/file?…`, je Query einer) gilt nur fuer so viele Bytes, dann reisst er ab.
    /// Einen frischen nennt die Seite `/hoster` bei jedem Aufruf.
    pub link_bytes: Option<u64>,
    /// Antwort eines abgelaufenen Links. 200: eine Webseite statt der Datei
    pub expired: u16,
    /// Der Link sieht gueltig aus, liefert aber nie ein Stueck der Datei (`Range`)
    pub probe_only: bool,
}

impl Config {
    pub fn new(size: u64) -> Self {
        Self {
            faults: vec![],
            retry_after: None,
            size,
            ranges: true,
            throttle_bps: None,
            latency: Duration::ZERO,
            max_conns: None,
            max_per_file: None,
            release_delay: None,
            drop_after: 0,
            drops: 0,
            etag: "\"v1\"".into(),
            last_modified: "Wed, 16 Dec 2026 10:00:00 GMT".into(),
            nodes: vec![],
            version: 0,
            patches: vec![],
            zeros: vec![],
            surplus: 0,
            max_part: None,
            filename: None,
            require_cookie: None,
            link_bytes: None,
            expired: 403,
            probe_only: false,
        }
    }

    /// Inhalt der Datei ab `offset`, so wie ihn dieser Server liefert
    pub fn fill(&self, buf: &mut [u8], offset: u64) {
        fill_version(buf, offset, self.version);
        let end = offset + buf.len() as u64;
        let mut each = |areas: &[(u64, u64)], f: fn(&mut u8)| {
            for &(a, b) in areas {
                let (a, b) = (a.clamp(offset, end), b.clamp(offset, end));
                buf[(a - offset) as usize..(b - offset) as usize].iter_mut().for_each(f);
            }
        };
        each(&self.patches, |b| *b ^= 0xFF);
        each(&self.zeros, |b| *b = 0);
    }

    /// SHA-256 der Datei, so wie sie dieser Server liefert
    pub fn sha256(&self) -> String {
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 16];
        let mut off = 0;
        while off < self.size {
            let n = ((self.size - off) as usize).min(buf.len());
            self.fill(&mut buf[..n], off);
            h.update(&buf[..n]);
            off += n as u64;
        }
        hex(&h.finalize())
    }
}

/// Zaehler, die Tests auswerten koennen.
#[derive(Default, Debug)]
pub struct Stats {
    pub requests: AtomicUsize,
    pub authorized_requests: AtomicUsize,
    pub active: AtomicUsize,
    pub peak_active: AtomicUsize,
    pub rejected: AtomicUsize,
    pub bytes_sent: AtomicU64,
    /// Absender jeder angenommenen Verbindung, auch ohne Anfrage
    pub peers: Mutex<Vec<IpAddr>>,
    /// Anfangsstelle jeder Anfrage (0 ohne `Range`), ohne die Ein-Byte-Abfrage
    pub starts: Mutex<Vec<u64>>,
    /// Aufrufe von `/hoster` ohne die Ein-Byte-Abfrage, zugleich die Nummer des letzten Links
    pub pages: AtomicUsize,
    /// Gelieferte Bytes je Link
    pub links: Mutex<HashMap<String, u64>>,
}

impl Stats {
    fn sent_by(&self, link: &str) -> u64 {
        self.links.lock().unwrap().get(link).copied().unwrap_or(0)
    }
}

struct Inner {
    cfg: Arc<Mutex<Config>>,
    stats: Arc<Stats>,
    drops_left: AtomicU32,
    /// Laufende Antworten pro Adresse
    per_file: PerFile,
}

type PerFile = Arc<Mutex<HashMap<String, usize>>>;

pub struct TestServer {
    pub addr: SocketAddr,
    pub stats: Arc<Stats>,
    cfg: Option<Arc<Mutex<Config>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl TestServer {
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    /// Ab jetzt anders antworten, z. B. mit einer neuen Fassung. Laufende Antworten bleiben.
    pub fn set(&self, cfg: Config) {
        *self.cfg.as_ref().expect("nur bei `spawn`").lock().unwrap() = cfg;
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

/// Startet den Server auf einem freien Port.
pub async fn spawn(cfg: Config) -> TestServer {
    let stats = Arc::new(Stats::default());
    let shared = Arc::new(Mutex::new(cfg.clone()));
    let inner = Arc::new(Inner {
        drops_left: AtomicU32::new(cfg.drops),
        cfg: shared.clone(),
        stats: stats.clone(),
        per_file: Default::default(),
    });
    let app = Router::new()
        .route("/file", get(serve_file))
        .route("/hoster", get(|State(s): State<Arc<Inner>>, headers: HeaderMap| async move {
            let probe = headers.contains_key(header::RANGE);
            let n = s.stats.pages.fetch_add(!probe as usize, Ordering::SeqCst) + 1;
            Response::builder()
                .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                .body(Body::from(format!("<h1>Film.bin</h1> 8 MB <a id=\"downloadButton\" href=\"/file?link={n}\">Download</a>")))
                .unwrap()
        }))
        .route("/redirect", get(|| async { redirect("/file") }))
        .route("/redirect2", get(|| async { redirect("/redirect") }))
        // Fehlerseite mit Status 200 unter einer Datei-Adresse (kommt bei Hostern oft vor)
        .route("/fake.rar", get(|| async {
            Response::builder()
                .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                .body(Body::from("<html><body>Datei nicht gefunden</body></html>"))
                .unwrap()
        }))
        .route("/page.html", get(|| async {
            Response::builder()
                .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                .body(Body::from("<html><body>hallo</body></html>"))
                .unwrap()
        }))
        .with_state(inner);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = stats.clone();
    let listener = listener.tap_io(move |io| {
        if let Ok(peer) = io.peer_addr() {
            seen.peers.lock().unwrap().push(peer.ip());
        }
    });
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    TestServer { addr, stats, cfg: Some(shared), handle }
}

fn redirect(to: &str) -> Response<Body> {
    Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, to)
        .body(Body::empty())
        .unwrap()
}

/// Inhalt der Testdatei an Position `i` (deterministisch, nicht trivial komprimierbar).
#[inline]
pub fn byte_at(i: u64) -> u8 {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    (x >> 56) as u8
}

pub fn fill(buf: &mut [u8], offset: u64) {
    for (k, b) in buf.iter_mut().enumerate() {
        *b = byte_at(offset + k as u64);
    }
}

/// SHA-256 der kompletten Testdatei.
pub fn expected_sha256(size: u64) -> String {
    expected_sha256_of(size, 0)
}

/// Wie [`fill`], aber fuer eine andere Fassung ([`Config::version`]).
pub fn fill_version(buf: &mut [u8], offset: u64, version: u8) {
    fill(buf, offset);
    buf.iter_mut().for_each(|b| *b ^= version);
}

pub fn expected_sha256_of(size: u64, version: u8) -> String {
    Config { version, ..Config::new(size) }.sha256()
}

pub fn sha256_file(path: &std::path::Path) -> String {
    use std::io::Read;
    let mut f = std::fs::File::open(path).unwrap();
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    hex(&h.finalize())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn parse_range(h: &HeaderMap, size: u64) -> Option<(u64, u64)> {
    let v = h.get(header::RANGE)?.to_str().ok()?;
    let spec = v.strip_prefix("bytes=")?;
    let (a, b) = spec.split_once('-')?;
    let start: u64 = a.trim().parse().ok()?;
    let end_incl: u64 = if b.trim().is_empty() {
        size.checked_sub(1)?
    } else {
        b.trim().parse::<u64>().ok()?.min(size.checked_sub(1)?)
    };
    (start <= end_incl).then_some((start, end_incl + 1))
}

/// Gibt beim Drop die aktive Verbindung wieder frei.
struct ActiveGuard(Arc<Stats>, Option<std::time::Duration>);
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        match self.1 {
            Some(d) => {
                let st = self.0.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(d).await;
                    st.active.fetch_sub(1, Ordering::SeqCst);
                });
            }
            None => {
                self.0.active.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }
}

/// Belegt einen Platz fuer eine Adresse.
struct FileGuard(PerFile, String);
impl Drop for FileGuard {
    fn drop(&mut self) {
        *self.0.lock().unwrap().get_mut(&self.1).unwrap() -= 1;
    }
}

fn busy(code: u16, cfg: &Config) -> Response<Body> {
    let mut rb = Response::builder().status(code);
    if let Some(v) = &cfg.retry_after {
        rb = rb.header(header::RETRY_AFTER, v);
    }
    rb.body(Body::from("busy")).unwrap()
}

async fn serve_file(State(s): State<Arc<Inner>>, uri: Uri, RawQuery(link): RawQuery, headers: HeaderMap) -> Response<Body> {
    let cfg = s.cfg.lock().unwrap().clone();
    let n = s.stats.requests.fetch_add(1, Ordering::SeqCst);
    if !cfg.latency.is_zero() {
        tokio::time::sleep(cfg.latency).await;
    }
    if let Some(c) = &cfg.require_cookie
        && headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) != Some(c.as_str())
    {
        return Response::builder().status(StatusCode::FORBIDDEN).body(Body::from("login")).unwrap();
    }
    let link = link.unwrap_or_default();
    let probe = headers.get(header::RANGE).is_some_and(|v| v == "bytes=0-0");
    if cfg.link_bytes.is_some_and(|max| s.stats.sent_by(&link) >= max) || cfg.probe_only && !probe && headers.contains_key(header::RANGE) {
        return Response::builder()
            .status(cfg.expired)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .body(Body::from("<html><body>Dieser Link ist abgelaufen</body></html>"))
            .unwrap();
    }

    let fault = match cfg.faults.as_slice() {
        [] => Fault::None,
        all => match all[n % all.len()] {
            f if probe && !matches!(f, Fault::Status(_)) => Fault::None,
            f => f,
        },
    };
    if let Fault::Status(code) = fault {
        s.stats.rejected.fetch_add(1, Ordering::SeqCst);
        return busy(code, &cfg);
    }

    let now = s.stats.active.fetch_add(1, Ordering::SeqCst) + 1;
    let same_file = {
        let mut all = s.per_file.lock().unwrap();
        let n = all.entry(uri.to_string()).or_default();
        *n += 1;
        *n
    };
    let guard = (ActiveGuard(s.stats.clone(), cfg.release_delay), FileGuard(s.per_file.clone(), uri.to_string()));
    if cfg.max_conns.is_some_and(|max| now > max) || cfg.max_per_file.is_some_and(|max| same_file > max) {
        s.stats.rejected.fetch_add(1, Ordering::SeqCst);
        return busy(503, &cfg);
    }
    s.stats.peak_active.fetch_max(now, Ordering::SeqCst);

    let (etag, date) = match cfg.nodes.as_slice() {
        [] => (cfg.etag.clone(), cfg.last_modified.clone()),
        nodes => nodes[n % nodes.len()].clone(),
    };
    // If-Range: passt der Validator nicht, kommt die ganze Datei (RFC 9110 13.1.5)
    let if_range_ok = headers
        .get(header::IF_RANGE)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|v| v == etag || v == date);
    let range = if cfg.ranges && if_range_ok { parse_range(&headers, cfg.size) } else { None };
    let (start, mut end) = range.unwrap_or((0, cfg.size));
    if let (Some(_), Some(max)) = (range, cfg.max_part) {
        end = end.min(start + max);
    }
    if !probe {
        s.stats.starts.lock().unwrap().push(start);
    }
    // Die erste Abfrage (ein Byte) beantwortet auch ein solcher Server noch richtig
    let surplus = match fault {
        Fault::Length(n) => n,
        _ if probe => 0,
        _ => cfg.surplus,
    };
    let wrong = surplus != 0;

    let mut rb = Response::builder()
        .header(header::CONTENT_TYPE, "application/octet-stream");
    for (k, v) in [(header::ETAG, etag), (header::LAST_MODIFIED, date)] {
        if !v.is_empty() {
            rb = rb.header(k, v);
        }
    }
    if !wrong {
        rb = rb.header(header::CONTENT_LENGTH, end - start);
    }
    if cfg.ranges {
        rb = rb.header(header::ACCEPT_RANGES, "bytes");
    }
    if let Some(name) = &cfg.filename {
        let enc: String = name
            .bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect();
        let v = format!("attachment; filename=\"fallback.bin\"; filename*=UTF-8''{enc}");
        rb = rb.header(header::CONTENT_DISPOSITION, HeaderValue::from_str(&v).unwrap());
    }
    if range.is_some() {
        rb = rb
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {}-{}/{}", start, end - 1, cfg.size));
    }

    // Abbruch fuer diese Antwort?
    let drop_at = if cfg.drops > 0
        && s.drops_left
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |d| d.checked_sub(1))
            .is_ok()
    {
        Some(start + cfg.drop_after)
    } else if let Fault::Drop(after) = fault {
        Some(start + after)
    } else {
        None
    };
    let hang_at = if let Fault::Hang(after) = fault { Some(start + after) } else { None };

    let end = if wrong { end.saturating_add_signed(surplus).max(start) } else { end };
    let throttle = if let Fault::Slow(bps) = fault { Some(bps) } else { cfg.throttle_bps };
    let cfg = Arc::new(cfg);
    let stats = s.stats.clone();
    let stream = futures_util::stream::unfold(
        (start, guard),
        move |(pos, guard)| {
            let (stats, cfg, link) = (stats.clone(), cfg.clone(), link.clone());
            async move {
                if pos >= end {
                    return None;
                }
                let over = !probe && cfg.link_bytes.is_some_and(|max| stats.sent_by(&link) >= max);
                if over || drop_at.is_some_and(|d| pos >= d) {
                    // Das bisher Gelieferte geht noch hinaus, sonst verwirft hyper es mit
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    return Some((Err(std::io::Error::other("simulierter Abbruch")), (end, guard)));
                }
                if hang_at.is_some_and(|h| pos >= h) {
                    std::future::pending::<()>().await;
                }
                let chunk = 16 * 1024u64;
                let mut n = (end - pos).min(chunk);
                if let Some(d) = drop_at {
                    n = n.min(d - pos).max(1);
                }
                if let Some(h) = hang_at {
                    n = n.min(h - pos).max(1);
                }
                if let Some(bps) = throttle {
                    tokio::time::sleep(Duration::from_secs_f64(n as f64 / bps as f64)).await;
                }
                let mut buf = vec![0u8; n as usize];
                cfg.fill(&mut buf, pos);
                stats.bytes_sent.fetch_add(n, Ordering::Relaxed);
                if !probe {
                    *stats.links.lock().unwrap().entry(link).or_default() += n;
                }
                Some((Ok::<Bytes, std::io::Error>(Bytes::from(buf)), (pos + n, guard)))
            }
        },
    );
    rb.body(Body::from_stream(stream)).unwrap()
}

/// Eine gespeicherte Antwort fuer [`spawn_pages`].
#[derive(Clone)]
pub struct Page {
    /// Pfad mit Query (`/api/x?y=1`) oder nur Pfad (passt dann fuer jede Query).
    pub path: String,
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
    /// Nur diese Methode beantworten (`None` = jede)
    pub method: Option<&'static str>,
    /// Nur beantworten, wenn der Cookie-Header diesen Text enthaelt
    pub needs_cookie: Option<String>,
    /// Nur beantworten, wenn der Formular-Inhalt alle diese Texte enthaelt
    pub needs_form: Vec<String>,
    /// Nur beantworten, wenn seit dem Start des Servers so viel Zeit vergangen ist
    pub not_before: Duration,
}

/// Protokoll einer Anfrage an [`spawn_pages`].
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub method: String,
    pub path: String,
    pub cookie: String,
    pub referer: String,
    pub body: String,
}

impl Page {
    pub fn html(path: &str, body: &str) -> Self {
        Self {
            path: path.into(),
            status: 200,
            content_type: "text/html; charset=utf-8".into(),
            body: body.into(),
            headers: vec![],
            method: None,
            needs_cookie: None,
            needs_form: vec![],
            not_before: Duration::ZERO,
        }
    }
    /// Datei als Anhang
    pub fn file(path: &str, name: &str, body: &[u8]) -> Self {
        let mut p = Self::html(path, "").header("Content-Disposition", &format!("attachment; filename=\"{name}\""));
        p.content_type = "application/octet-stream".into();
        p.body = body.into();
        p
    }
    pub fn redirect(path: &str, to: &str) -> Self {
        Self::html(path, "").status(302).header("Location", to)
    }
    pub fn post(mut self, form: &[&str]) -> Self {
        self.method = Some("POST");
        self.needs_form = form.iter().map(|s| s.to_string()).collect();
        self
    }
    pub fn needs_cookie(mut self, c: &str) -> Self {
        self.needs_cookie = Some(c.into());
        self
    }
    pub fn not_before(mut self, d: Duration) -> Self {
        self.not_before = d;
        self
    }
    pub fn json(path: &str, body: &str) -> Self {
        let mut p = Self::html(path, body);
        p.content_type = "application/json".into();
        p
    }
    pub fn status(mut self, s: u16) -> Self {
        self.status = s;
        self
    }
    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
}

/// Server mit gespeicherten Seiten; [`PageServer::set`] tauscht sie waehrend des Tests aus.
pub struct PageServer {
    pub srv: TestServer,
    pages: Arc<std::sync::Mutex<Vec<Page>>>,
    hits: Arc<std::sync::Mutex<Vec<Hit>>>,
}

impl PageServer {
    pub fn hits(&self) -> Vec<Hit> {
        self.hits.lock().unwrap().clone()
    }
    pub fn url(&self, path: &str) -> String {
        self.srv.url(path)
    }
    pub fn set(&self, pages: Vec<Page>) {
        *self.pages.lock().unwrap() = pages;
    }
}

/// Server, der nur feste Seiten ausliefert (fuer Hoster-Tests mit gespeicherten Antworten).
/// Unbekannte Pfade: 404. `stats.requests` zaehlt alle Anfragen.
pub async fn spawn_pages(pages: Vec<Page>) -> PageServer {
    let stats = Arc::new(Stats::default());
    let st = stats.clone();
    let pages = Arc::new(std::sync::Mutex::new(pages));
    let shared = pages.clone();
    let hits: Arc<std::sync::Mutex<Vec<Hit>>> = Default::default();
    let log = hits.clone();
    let started = std::time::Instant::now();
    let app = Router::new().fallback(move |method: axum::http::Method, uri: axum::http::Uri, headers: axum::http::HeaderMap, body: String| {
        let pages = pages.clone();
        let st = st.clone();
        let log = log.clone();
        async move {
            st.requests.fetch_add(1, Ordering::SeqCst);
            if headers.contains_key(header::AUTHORIZATION) {
                st.authorized_requests.fetch_add(1, Ordering::SeqCst);
            }
            let pq = uri.path_and_query().map(|p| p.as_str().to_string()).unwrap_or_default();
            let pages = pages.lock().unwrap().clone();
            let get = |k| headers.get(k).and_then(|v: &HeaderValue| v.to_str().ok()).unwrap_or_default().to_string();
            let cookie = get(header::COOKIE);
            log.lock().unwrap().push(Hit {
                method: method.to_string(),
                path: pq.clone(),
                cookie: cookie.clone(),
                referer: get(header::REFERER),
                body: body.clone(),
            });
            let fits = |p: &&Page| {
                p.method.is_none_or(|m| m == method.as_str())
                    && p.needs_cookie.as_ref().is_none_or(|c| cookie.contains(c.as_str()))
                    && p.needs_form.iter().all(|f| body.contains(f.as_str()))
                    && started.elapsed() >= p.not_before
            };
            let p = pages
                .iter()
                .find(|p| p.path == pq && fits(p))
                .or_else(|| pages.iter().find(|p| p.path == uri.path() && fits(p)));
            match p {
                Some(p) => {
                    let mut b = Response::builder().status(p.status).header(header::CONTENT_TYPE, p.content_type.as_str());
                    for (k, v) in &p.headers {
                        b = b.header(k.as_str(), v.as_str());
                    }
                    b.body(Body::from(p.body.clone())).unwrap()
                }
                None => Response::builder().status(StatusCode::NOT_FOUND).body(Body::from("404")).unwrap(),
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    PageServer { srv: TestServer { addr, stats, cfg: None, handle }, pages: shared, hits }
}
