//! Allgemeiner Aufloeser: findet den Download auf beliebigen Webseiten.
//!
//! Erkannt wird am Aufbau der Seite (Knoepfe, Formulare, Skripte, Dateiname in der
//! Ueberschrift), nie am Namen des Hosters. Was als Download gilt, entscheidet am Ende
//! immer der Server: nur eine Antwort, die wirklich eine Datei ist, zaehlt.
//!
//! Captchas werden nicht umgangen: solche Seiten gehen an den Browser des Nutzers.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use base64::Engine as _;
use dom_query::{Document, Selection};
use regex::Regex;
use url::Url;
use velo_engine::reqwest::cookie::{CookieStore, Jar};
use velo_engine::reqwest::{Client, Response, StatusCode, header};

use crate::{Error, Resolved, Result, TOO_SLOW, check_limit};

/// Seiten pro Link (Startseite, Zwischenseiten, Formular-Antworten)
const MAX_PAGES: usize = 5;
const MAX_BODY: usize = 2 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;
/// Kandidaten pro Seite bzw. Dateien in einer Liste
const MAX_TRIES: usize = 8;
const MAX_FILES: usize = 60;
/// Weitere Eintraege eines Ordners, ohne sie einzeln abzufragen
const MAX_LISTED: usize = 2000;
const PARALLEL: usize = 6;

#[derive(Debug)]
pub enum Found {
    File(Resolved),
    /// Mehrere Dateien auf der Seite: der Nutzer waehlt aus
    Files(Vec<Resolved>),
    /// Geht nur im Browser (JavaScript, Captcha, lange Wartezeit)
    Browser { filename: Option<String>, captcha: bool },
    /// Gewoehnliche Webseite ohne Download
    Page,
}

#[derive(Clone, Debug)]
pub struct Options {
    /// Seite ist sicher ein Filehoster: ohne Fund im Browser weitermachen
    pub hoster: bool,
    /// So lange wird ein Countdown hier abgewartet, laengere laufen im Browser
    pub max_wait: Duration,
    pub timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self { hoster: false, max_wait: Duration::from_secs(20), timeout: Duration::from_secs(90) }
    }
}

/// Sucht den Download hinter `url`. `client` darf Weiterleitungen nicht selbst verfolgen
/// (`Engine::page_client`), sonst gehen Cookies verloren.
pub async fn discover(client: &Client, url: &str, headers: &[(String, String)], opts: Options) -> Result<Found> {
    let mut start = Url::parse(url).map_err(|e| Error::Parse(e.to_string()))?;
    start.set_fragment(None);
    let session = Session::new(client.clone(), &start, headers);
    let limit = opts.timeout;
    if let Ok(found) = tokio::time::timeout(limit, session.run(start, opts)).await {
        return found;
    }
    // Seite gelesen und als Hoster erkannt, nur ein Link dahinter haengt: im Browser weiter
    match session.hoster_page.into_inner().unwrap() {
        Some((filename, captcha)) => Ok(Found::Browser { filename, captcha }),
        None => Err(Error::Network(TOO_SLOW.into())),
    }
}

// ---------- Anfragen mit Cookies ----------

struct Session {
    client: Client,
    /// Cookies nur fuer diese eine Aufloesung
    jar: Jar,
    user_agent: Option<String>,
    start_referer: Option<String>,
    allow_private: bool,
    /// Bisher erkannt (Dateiname, Captcha), falls die Zeit ablaeuft
    hoster_page: Mutex<Option<(Option<String>, bool)>>,
}

enum Answer {
    File(Resolved),
    Html { url: Url, body: String, challenge: bool },
    Json { url: Url, body: String },
    /// Fehlerstatus statt Inhalt
    Failed(Error),
    Other,
}

/// Ergebnis der Kandidaten einer Seite
#[derive(Default)]
struct Tried {
    files: Vec<Resolved>,
    /// Anderer Name, gleicher Dateityp: nur, wenn sich nichts Besseres findet
    spare: Option<Resolved>,
    /// Zwischenseiten
    pages: Vec<Answer>,
    /// Der Download-Knopf meldet eine Sperre
    limited: Option<Error>,
}

impl Session {
    fn new(client: Client, start: &Url, headers: &[(String, String)]) -> Self {
        let get = |n: &str| headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.clone());
        let jar = Jar::default();
        for c in get("cookie").unwrap_or_default().split(';').map(str::trim).filter(|c| c.contains('=')) {
            jar.add_cookie_str(&format!("{c}; path=/"), start);
        }
        Self {
            client,
            jar,
            user_agent: get("user-agent"),
            start_referer: get("referer"),
            allow_private: start.host_str().is_some_and(is_private_host),
            hoster_page: Mutex::default(),
        }
    }

    /// Header, die ein Browser fuer `url` schicken wuerde.
    fn headers_for(&self, url: &Url, from: Option<&Url>) -> Vec<(String, String)> {
        let mut h = Vec::new();
        if let Some(c) = self.jar.cookies(url).and_then(|v| v.to_str().ok().map(str::to_string)) {
            h.push(("Cookie".into(), c));
        }
        if let Some(r) = from.map_or_else(|| self.start_referer.clone(), |f| referer(f, url)) {
            h.push(("Referer".into(), r));
        }
        if let Some(ua) = &self.user_agent {
            h.push(("User-Agent".into(), ua.clone()));
        }
        h
    }

    /// Fremde Seiten duerfen Velo nicht ins Heimnetz schicken.
    fn allowed(&self, url: &Url) -> bool {
        matches!(url.scheme(), "http" | "https") && (self.allow_private || !url.host_str().is_none_or(is_private_host))
    }

    async fn fetch(&self, url: Url, form: Option<&[(String, String)]>, from: Option<&Url>) -> Result<Answer> {
        let mut url = url;
        let mut form = form.map(encode_form);
        for _ in 0..=MAX_REDIRECTS {
            if !self.allowed(&url) {
                return Ok(Answer::Other);
            }
            let sent = self.headers_for(&url, from);
            let foreign = from.is_some_and(|f| !same_site(f, &url));
            let mut rq = match &form {
                Some(body) => self
                    .client
                    .post(url.clone())
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(body.clone()),
                None => self.client.get(url.clone()),
            };
            for (k, v) in &sent {
                rq = rq.header(k.as_str(), v.as_str());
            }
            let resp = rq.timeout(Duration::from_secs(if foreign { 10 } else { 20 })).send().await?;
            let set: Vec<_> = resp.headers().get_all(header::SET_COOKIE).iter().cloned().collect();
            self.jar.set_cookies(&mut set.iter(), &url);

            if let Some(next) = redirect_target(&resp, &url) {
                if url.scheme() == "https" && next.scheme() == "http" {
                    return Ok(Answer::Other);
                }
                if !matches!(resp.status(), StatusCode::TEMPORARY_REDIRECT | StatusCode::PERMANENT_REDIRECT) {
                    form = None;
                }
                url = next;
                continue;
            }
            return read_answer(resp, url, sent, form.is_some()).await;
        }
        Err(Error::Network("zu viele Weiterleitungen".into()))
    }

    async fn run(&self, start: Url, opts: Options) -> Result<Found> {
        let mut seen: HashSet<String> = HashSet::from([start.to_string()]);
        let mut forms_sent: HashSet<String> = HashSet::new();
        let mut queue = VecDeque::from([self.fetch(start, None, None).await?]);
        let mut name: Option<String> = None;
        let mut captcha = false;
        let mut too_long = false;
        let mut looks_like_hoster = opts.hoster;
        let mut spare: Option<Resolved> = None;
        let mut limited: Option<Error> = None;

        for step in 0..MAX_PAGES {
            let Some(answer) = queue.pop_front() else { break };
            let (url, page) = match answer {
                Answer::File(r) => return Ok(Found::File(with_name(r, name.as_deref()))),
                Answer::Failed(e) if step == 0 => return Err(e),
                Answer::Failed(e @ Error::Limited { .. }) => return Err(e),
                Answer::Failed(_) | Answer::Other => continue,
                Answer::Json { url, body } => {
                    let page = Analysis { candidates: json_links(&body, &url), ..Default::default() };
                    (url, page)
                }
                Answer::Html { challenge: true, .. } => return Ok(Found::Browser { filename: name, captcha: true }),
                Answer::Html { url, body, .. } => {
                    let page = analyze(&body, &url);
                    (url, page)
                }
            };
            if page.filename.is_some() {
                name = page.filename.clone();
            }
            if step == 0 {
                if page.gone {
                    return Err(Error::Offline("Der Hoster meldet: Datei nicht gefunden".into()));
                }
                // Normale Webseiten nicht absuchen: keine unnoetigen Anfragen
                if !(opts.hoster || page.filename.is_some() || page.listing || (page.control && page.shows_size)) {
                    return Ok(Found::Page);
                }
            }
            looks_like_hoster |= page.control || page.captcha;
            captcha |= page.captcha;
            if looks_like_hoster {
                *self.hoster_page.lock().unwrap() = Some((name.clone(), captcha));
            }

            let mut tried = self.try_candidates(&page, &url, name.as_deref(), &mut seen).await;
            match tried.files.len() {
                0 => {}
                1 if !page.listing => return Ok(Found::File(with_name(tried.files.remove(0), name.as_deref()))),
                _ => return Ok(Found::Files(tried.files)),
            }
            if let Some(seconds) = page.limited {
                return Err(Error::Limited { retry_after: Some(seconds) });
            }
            spare = spare.or(tried.spare);
            limited = limited.or(tried.limited);
            if page.captcha {
                break;
            }
            if let Some(form) = page.form
                && forms_sent.insert(form.fingerprint())
            {
                if page.wait > opts.max_wait.as_secs() {
                    too_long = true;
                    break;
                }
                if page.wait > 0 {
                    tokio::time::sleep(Duration::from_secs(page.wait + 1)).await;
                }
                let next = if form.post {
                    self.fetch(form.action, Some(&form.fields), Some(&url)).await?
                } else {
                    // Wie im Browser: die Felder ersetzen vorhandene Parameter
                    let mut u = form.action;
                    u.query_pairs_mut().clear().extend_pairs(&form.fields);
                    self.fetch(u, None, Some(&url)).await?
                };
                queue.push_front(next);
            }
            queue.extend(tried.pages);
        }
        if !captcha && !too_long {
            if let Some(e) = limited {
                return Err(e);
            }
            if let Some(f) = spare {
                return Ok(Found::File(f));
            }
        }
        Ok(if looks_like_hoster { Found::Browser { filename: name, captcha } } else { Found::Page })
    }

    /// Prueft die Kandidaten einer Seite.
    async fn try_candidates(
        &self,
        page: &Analysis,
        from: &Url,
        name: Option<&str>,
        seen: &mut HashSet<String>,
    ) -> Tried {
        // Ist der Dateiname bekannt, wird eine einzige Datei gesucht
        let (max, parallel) = if name.is_some() { (MAX_TRIES, 1) } else { (MAX_FILES, PARALLEL) };
        // Ohne bekannten Namen ist ein Link wie "Unsere App" neben dem Download-Knopf nicht gemeint
        let skip_asides = name.is_none() && page.control && !page.listing;
        let todo: Vec<&Candidate> = page
            .candidates
            .iter()
            .filter(|c| !(skip_asides && c.aside) && seen.insert(c.url.to_string()))
            .take(max)
            .collect();
        let mut out = Tried::default();
        for chunk in todo.chunks(parallel) {
            let jobs = chunk.iter().map(|c| self.fetch(c.url.clone(), None, Some(from)));
            for (c, r) in chunk.iter().zip(futures_util::future::join_all(jobs).await) {
                match r {
                    Ok(Answer::File(f)) => match name.map(|n| fits_name(&f, n)) {
                        Some(Fit::Same) => return Tried { files: vec![f], ..Default::default() },
                        Some(Fit::Different) => {} // Werbung statt der gesuchten Datei
                        // Nennt der Link selbst einen anderen Namen, ist es eine andere Datei
                        Some(Fit::Renamed) => {
                            if c.control && c.name.is_none() {
                                out.spare.get_or_insert(f);
                            }
                        }
                        Some(Fit::Similar) | None => out.files.push(f),
                    },
                    // Ordner: jede Datei hat ihre eigene Seite, die beim Start aufgeloest wird
                    Ok(Answer::Html { challenge: false, .. }) if page.listing && c.name.is_some() => {
                        let mut f = Resolved::new(c.url.as_str());
                        f.filename = c.name.clone();
                        out.files.push(f);
                    }
                    Ok(a @ (Answer::Html { .. } | Answer::Json { .. }))
                        if c.control && out.pages.len() < 2 && same_site(&c.url, from) =>
                    {
                        out.pages.push(a);
                    }
                    Ok(Answer::Failed(e @ Error::Limited { .. })) if c.control && same_site(&c.url, from) => {
                        out.limited.get_or_insert(e);
                    }
                    _ => {}
                }
            }
        }
        if name.is_some() {
            out.files.truncate(1);
        }
        let mut urls = HashSet::new();
        out.files.retain(|f| urls.insert(f.url.clone()));
        if page.listing {
            // Sehr grosse Ordner: der Rest wird erst beim Start geprueft
            let rest = page.candidates.iter().filter(|c| download_ext(&c.url) && self.allowed(&c.url));
            for c in rest.filter(|c| seen.insert(c.url.to_string())).take(MAX_LISTED) {
                let mut f = Resolved::new(c.url.as_str());
                f.filename = velo_engine::filename::from_url(c.url.as_str());
                f.headers = self.headers_for(&c.url, Some(from));
                out.files.push(f);
            }
        } else if let Some(first) = out.files.first()
            && first.filename.is_some()
            && out.files.iter().all(|f| f.filename == first.filename && f.size == first.size)
        {
            out.files.truncate(1); // dieselbe Datei auf mehreren Servern
        }
        out
    }
}

/// Nennt der Server keinen Namen, gilt der von der Seite.
fn with_name(mut f: Resolved, name: Option<&str>) -> Resolved {
    if f.filename.is_none() {
        f.filename = name.map(str::to_string);
    }
    f
}

fn encode_form(fields: &[(String, String)]) -> String {
    url::form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish()
}

fn redirect_target(resp: &Response, url: &Url) -> Option<Url> {
    if !matches!(resp.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let loc = std::str::from_utf8(resp.headers().get(header::LOCATION)?.as_bytes()).ok()?;
    url.join(loc).ok()
}

/// Wie im Browser: eigene Seite volle Adresse, fremde nur die Herkunft, nie von https zu http.
fn referer(from: &Url, to: &Url) -> Option<String> {
    if from.scheme() == "https" && to.scheme() == "http" {
        return None;
    }
    let mut r = from.clone();
    r.set_fragment(None);
    let _ = r.set_username("");
    let _ = r.set_password(None);
    if from.origin() != to.origin() {
        r.set_path("/");
        r.set_query(None);
    }
    Some(r.to_string())
}

async fn read_answer(mut resp: Response, url: Url, sent: Vec<(String, String)>, posted: bool) -> Result<Answer> {
    let challenge = resp.headers().get("cf-mitigated").is_some_and(|v| v == "challenge");
    if !challenge && let Err(e) = check_limit(&resp) {
        return Ok(Answer::Failed(e));
    }
    let st = resp.status();
    let get = |k: header::HeaderName| {
        resp.headers().get(k).and_then(|v| std::str::from_utf8(v.as_bytes()).ok()).unwrap_or_default().to_string()
    };
    let ct = get(header::CONTENT_TYPE).to_ascii_lowercase();
    let disposition = get(header::CONTENT_DISPOSITION);
    let html = ct.starts_with("text/html") || ct.starts_with("application/xhtml");
    if matches!(st, StatusCode::NOT_FOUND | StatusCode::GONE) {
        return Ok(Answer::Failed(Error::Offline(format!("HTTP {}", st.as_u16()))));
    }
    let error_page = html && matches!(st.as_u16(), 401 | 403 | 429 | 503);
    if !st.is_success() && !error_page {
        return Ok(Answer::Failed(Error::Network(format!("HTTP {}", st.as_u16()))));
    }
    let named = velo_engine::filename::from_content_disposition(&disposition);
    let attachment = named.is_some() || disposition.to_ascii_lowercase().starts_with("attachment");
    let ext = velo_links::is_file_name(url.path());
    let text = ct.starts_with("text/") || ["json", "javascript", "xml"].iter().any(|t| ct.contains(t));
    if st.is_success() && !html && (attachment || !text || ext) {
        if posted {
            // Datei kommt nur als Antwort auf das Formular: laesst sich nicht neu anfordern
            return Ok(Answer::Other);
        }
        let mut r = Resolved::new(url.as_str());
        r.size = resp.content_length();
        r.filename = named.or_else(|| ext.then(|| velo_engine::filename::from_url(url.as_str())).flatten());
        r.headers = sent;
        return Ok(Answer::File(r));
    }
    if !html && !ct.contains("json") {
        return Ok(Answer::Other);
    }
    let body = decode_body(&read_body(&mut resp).await?, &ct);
    if html && !challenge && st == StatusCode::SERVICE_UNAVAILABLE && !needs_browser(&body, &url) {
        return Ok(Answer::Failed(Error::Limited { retry_after: None }));
    }
    Ok(if html { Answer::Html { url, body, challenge } } else { Answer::Json { url, body } })
}

/// Kann ein Browser mit dieser Fehlerseite mehr anfangen? Eine Schutzseite prueft mit Skript, Formular
/// oder Weiterleitung. Fehlt all das, meldet der Server nur seine Ueberlastung.
fn needs_browser(body: &str, url: &Url) -> bool {
    let doc = Document::from(body);
    let refresh = |n: Selection| attr(&n, "http-equiv").eq_ignore_ascii_case("refresh");
    let page = analyze(body, url);
    page.captcha
        || page.control
        || doc.select("script, form, iframe, button, [onclick]").exists()
        || doc.select("meta[http-equiv]").iter().any(refresh)
}

/// Liest hoechstens [`MAX_BODY`] Bytes.
pub(crate) async fn read_body(resp: &mut Response) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_BODY {
            body.truncate(MAX_BODY);
            break;
        }
    }
    Ok(body)
}

/// Text einer Seite. Ohne gueltiges UTF-8 gilt der westeuropaeische Zeichensatz alter Seiten,
/// sonst gingen Umlaute in Dateinamen verloren.
pub(crate) fn decode_body(body: &[u8], content_type: &str) -> String {
    static CHARSET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)charset\s*=\s*["']?([\w-]+)"#).unwrap());
    let head = String::from_utf8_lossy(&body[..body.len().min(2048)]);
    let charset = CHARSET
        .captures(content_type)
        .or_else(|| CHARSET.captures(&head))
        .map(|c| c[1].to_ascii_lowercase())
        .unwrap_or_default();
    let western = match charset.as_str() {
        "iso-8859-1" | "iso8859-1" | "latin1" | "iso-8859-15" | "windows-1252" | "cp1252" => true,
        // `error_len` fehlt, wenn nur das abgeschnittene Ende stoert
        "" => std::str::from_utf8(body).is_err_and(|e| e.error_len().is_some()),
        _ => false,
    };
    if !western {
        return String::from_utf8_lossy(body).into_owned();
    }
    // Windows-1252, 0x80 bis 0x9F; alles andere entspricht Latin-1
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“',
        '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    body.iter().map(|&b| if (0x80..0xa0).contains(&b) { HIGH[usize::from(b - 0x80)] } else { b as char }).collect()
}

/// Adresse im Heimnetz oder auf diesem Rechner?
pub fn is_private_host(host: &str) -> bool {
    let h = host.trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    if let Ok(ip) = h.parse::<IpAddr>() {
        return match ip.to_canonical() {
            IpAddr::V4(a) => {
                let o = a.octets();
                a.is_private()
                    || a.is_loopback()
                    || a.is_link_local()
                    || a.is_unspecified()
                    || a.is_broadcast()
                    || (o[0] == 100 && (64..128).contains(&o[1]))
            }
            IpAddr::V6(a) => a.is_loopback() || a.is_unspecified() || a.is_unique_local() || a.is_unicast_link_local(),
        };
    }
    !h.contains('.')
        || [".localhost", ".local", ".lan", ".internal", ".home", ".box", ".home.arpa", ".ip", ".intranet", ".corp"].iter().any(|s| h.ends_with(s))
}

/// Gleiche Seite, Subdomains eingeschlossen (grob, ohne Liste der oeffentlichen Endungen).
fn same_site(a: &Url, b: &Url) -> bool {
    fn site(u: &Url) -> String {
        let h = u.host_str().unwrap_or("").to_ascii_lowercase();
        if h.parse::<IpAddr>().is_ok() || h.starts_with('[') {
            return h;
        }
        let p: Vec<&str> = h.split('.').collect();
        let n = p.len();
        let shared = ["co", "com", "net", "org", "gov", "edu", "ac", "or", "ne", "go", "gob", "nom", "ltd", "plc"];
        let keep = if n >= 3 && p[n - 1].len() == 2 && shared.contains(&p[n - 2]) { 3 } else { 2 };
        p[n.saturating_sub(keep)..].join(".")
    }
    site(a) == site(b)
}

// ---------- Dateinamen ----------

#[derive(Debug, PartialEq)]
enum Fit {
    Same,
    /// Ein Name steckt im anderen ("[seite] Film.mkv"), oder der Server nennt keinen
    Similar,
    /// Ganz anderer Name, aber gleicher Dateityp
    Renamed,
    Different,
}

fn fits_name(f: &Resolved, wanted: &str) -> Fit {
    let Some(got) = &f.filename else { return Fit::Similar };
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
    };
    let (a, b) = (words(got), words(wanted));
    if a.concat() == b.concat() {
        return Fit::Same;
    }
    let (ext, wanted_ext) = (velo_links::file_extension(got), velo_links::file_extension(wanted));
    // Vorschaubild oder ein anderer Teil des Archivs
    if ext != wanted_ext && ext.as_deref().is_some_and(|e| WEB_ASSETS.contains(&e))
        || matches!((part_number(got), part_number(wanted)), (Some(x), Some(y)) if x != y)
    {
        return Fit::Different;
    }
    let within = |long: &[String], short: &[String]| !short.is_empty() && long.windows(short.len()).any(|w| w == short);
    if within(&a, &b) || within(&b, &a) {
        return Fit::Similar;
    }
    if ext == wanted_ext { Fit::Renamed } else { Fit::Different }
}

/// Nummer im Archivsatz: part02.rar, .r02, .z02, .002
fn part_number(name: &str) -> Option<u32> {
    static PART: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(?:\.part(\d{1,4})\.[a-z0-9]{2,3}|\.[rz](\d{2,3})|\.(\d{3}))$").unwrap());
    let c = PART.captures(name)?;
    c.iter().skip(1).flatten().next()?.as_str().parse().ok()
}

/// Text ohne die eigene Adresse der Seite: "Nachrichten - example.pt" ist keine Datei.
fn without_host(text: &str, page: &Url) -> String {
    let host = page.host_str().unwrap_or("").to_ascii_lowercase();
    let site = host.rmatch_indices('.').nth(1).map_or(host.as_str(), |(i, _)| &host[i + 1..]);
    let mut text = text.to_string();
    if !velo_links::is_file_name(site) || host.parse::<IpAddr>().is_ok() {
        return text;
    }
    let lower = text.to_ascii_lowercase();
    for (i, _) in lower.match_indices(site) {
        let end = i + site.len();
        // ".mkv" dahinter: Teil eines Dateinamens
        let mut after = lower[end..].chars();
        let part_of_name = match after.next() {
            Some('.') => after.next().is_some_and(char::is_alphanumeric),
            Some(c) => c.is_alphanumeric() || c == '-' || c == '_',
            None => false,
        };
        if !part_of_name && !lower[..i].ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_') {
            text.replace_range(i..end, &" ".repeat(site.len()));
        }
    }
    text
}

/// Erster Dateiname in einem Text ("Download Film 2024.mkv (1 GB)" -> "Film 2024.mkv").
fn filename_in(text: &str) -> Option<String> {
    static LEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^\s*(?:free\s+)?(?:download|datei|file)(?:\s*:|\s)\s*").unwrap());
    for line in text.lines() {
        // Ende der Endung hinter dem Punkt an `dot`, falls es eine Dateiendung ist
        // oder (hinter einer solchen) eine Teilnummer wie ".013"
        let ext_at = |dot: usize, part: bool| -> Option<usize> {
            let rest = &line[dot + 1..];
            let len = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
            let ext = &rest[..len];
            (velo_links::is_file_extension(&ext.to_ascii_lowercase())
                || (part && len == 3 && ext.bytes().all(|b| b.is_ascii_digit())))
            .then_some(dot + 1 + len)
        };
        for (i, _) in line.match_indices('.') {
            let Some(mut end) = ext_at(i, false) else { continue };
            // "archiv.7z.001"
            while line[end..].starts_with('.') {
                match ext_at(end, true) {
                    Some(e) => end = e,
                    None => break,
                }
            }
            // verbotene Zeichen sind alle ein Byte lang
            let begin = line[..i].rfind(['/', '\\', ':', '"', '<', '>', '|', '*', '?']).map_or(0, |b| b + 1);
            let name = LEAD.replace(&line[begin..end], "").trim().to_string();
            if name.len() > 3 && !name.starts_with('.') && name.chars().count() <= 200 {
                return Some(name);
            }
        }
    }
    None
}

// ---------- Seite auswerten ----------

#[derive(Debug)]
struct Candidate {
    url: Url,
    score: i32,
    /// Sieht wie ein Download-Knopf aus (nicht nur ein Link auf eine Datei)
    control: bool,
    /// Dateiname im Linktext
    name: Option<String>,
    /// Link auf eine Datei, deren Text weder "Download" noch einen Dateinamen nennt
    aside: bool,
}

#[derive(Debug)]
struct Form {
    action: Url,
    post: bool,
    fields: Vec<(String, String)>,
}

impl Form {
    /// Gleiches Formular nur einmal schicken. Zufallswerte zaehlen nicht.
    fn fingerprint(&self) -> String {
        let f: Vec<String> =
            self.fields.iter().map(|(k, v)| if k.starts_with("op") { format!("{k}={v}") } else { k.clone() }).collect();
        format!("{} {}", self.action, f.join("&"))
    }
}

#[derive(Default, Debug)]
struct Analysis {
    filename: Option<String>,
    captcha: bool,
    gone: bool,
    /// Dateiliste ("Index of ...")
    listing: bool,
    /// Download-Knopf oder -Formular vorhanden
    control: bool,
    /// Dateigroesse im Text ("1.2 GB")
    shows_size: bool,
    /// Countdown in Sekunden
    wait: u64,
    /// Sperre bis zum naechsten Download
    limited: Option<u64>,
    candidates: Vec<Candidate>,
    form: Option<Form>,
}

static DOWNLOAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)download|herunterladen|runterladen|t[ée]l[ée]charg|descargar|scarica|baixar|pobierz|[iİ]ndir\b|скачать|下载|下載|ダウンロード|다운로드|\bget (?:file|link)|\bdl\b").unwrap()
});
static AVOID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)premium|regist(?:er|r)|sign[ _-]?(?:up|in)\b|log[ _-]?in\b|anmelden|upgrade|pricing|checkout|\bbuy\b|kaufen|abuse|dmca|report|\bfaq\b|\bterms\b|privacy|app-?store|google play|how[ -]to|contact|delete|l[öo]schen|remove[ _-]?(?:file|download|link)|log[ _-]?out|abmelden|unsubscribe").unwrap()
});
static FREE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)free|kostenlos|gratis|slow|regular|standard").unwrap());

/// Endungen, die auf Webseiten meist nur Beiwerk sind.
const WEB_ASSETS: &[&str] =
    &["jpg", "jpeg", "png", "gif", "webp", "avif", "bmp", "svg", "ico", "ttf", "otf", "woff2", "json", "xml", "txt", "vtt"];

pub(crate) fn has_captcha_dom(doc: &Document) -> bool {
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)captcha|security.?code|^code$").unwrap());
    doc.select(".g-recaptcha, .h-captcha, .cf-turnstile, [data-sitekey], iframe[src*='captcha'], #challenge-form").exists()
        || doc.select("input").iter().any(|i| {
            let ty = attr(&i, "type").to_ascii_lowercase();
            !matches!(ty.as_str(), "hidden" | "submit" | "button" | "checkbox" | "radio") && CODE.is_match(&attr(&i, "name"))
        })
}

fn attr(n: &Selection<'_>, name: &str) -> String {
    n.attr(name).map(|s| s.to_string()).unwrap_or_default()
}

/// Anfang eines Texts, Leerraum zusammengefasst.
fn cut(s: &str, max: usize) -> String {
    let mut out = String::new();
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
        if out.len() > 4 * max {
            break;
        }
    }
    out.chars().take(max).collect()
}

fn short(s: &str) -> String {
    cut(s, 120)
}

/// Zeile, in die ein ganzer Dateiname passt
fn line(s: &str) -> String {
    cut(s, 300)
}

/// Text mit Leerzeichen zwischen den Elementen, sonst klebt "5 MB" an "Download".
fn spaced_text(doc: &Document, sel: &str) -> String {
    let mut out = String::new();
    for root in doc.select(sel).nodes() {
        for n in root.descendants_it().filter(|n| n.is_text()) {
            out.push_str(&n.text());
            out.push(' ');
        }
    }
    out
}

/// Alles, was ein Element beschreibt: Text, Kennung, Klasse, Beschriftung.
fn describe(n: &Selection<'_>) -> String {
    let mut s = short(&n.text());
    for a in ["id", "class", "title", "aria-label", "value", "name"] {
        s.push(' ');
        s.push_str(&short(&attr(n, a)));
    }
    s
}

/// Kaufen, Anmelden, Loeschen ...: nie anklicken. Im Dateinamen zaehlen diese Woerter nicht.
fn unwanted(what: &str) -> bool {
    AVOID.is_match(what) && filename_in(what).is_none()
}

/// Das Gleiche fuer eine Adresse, Teil fuer Teil.
fn unwanted_url(url: &str) -> bool {
    AVOID.is_match(url) && url.split(['/', '?', '&', '=']).any(unwanted)
}

fn is_download_control(what: &str) -> bool {
    DOWNLOAD.is_match(what) && !unwanted(what)
}

fn analyze(html: &str, page: &Url) -> Analysis {
    static SIZE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b\d+(?:[.,]\d+)?\s?(?:[KMGT]i?B|bytes)\b").unwrap());
    static GONE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:file|datei|link)\s+(?:was |has been |is |wurde |ist )?(?:not found|no longer|nicht (?:gefunden|mehr)|deleted|removed|gel[öo]scht|expired|unavailable|does not exist)").unwrap()
    });
    let doc = Document::from(html);
    let base = doc.select("base[href]").attr("href").and_then(|b| page.join(&b).ok()).unwrap_or_else(|| page.clone());
    let text_of = |sel: &str| doc.select(sel).iter().map(|n| without_host(&line(&n.text()), page)).collect::<Vec<_>>().join("\n");
    let heads = text_of("title, h1, h2, h3");

    let mut scripts: Vec<String> = doc.select("script").iter().map(|s| s.text().to_string()).collect();
    scripts.extend(doc.select("[onclick]").iter().map(|n| attr(&n, "onclick")));
    let scripts = scripts.join("\n");
    doc.select("script, style, noscript").remove();
    let body = spaced_text(&doc, "body");

    // Name der einen Datei dieser Seite, sichere Quellen zuerst
    let strong = doc
        .select("input[name='fname'], input[name='filename']")
        .attr("value")
        .and_then(|v| filename_in(&v))
        .or_else(|| filename_in(&text_of("h1")))
        .or_else(|| doc.select("meta[property='og:title']").attr("content").and_then(|v| filename_in(&without_host(&v, page))))
        .or_else(|| filename_in(&text_of("title")));
    // Viele verlinkte Dateinamen: Ordner, kein einzelner Download
    let linked: HashSet<String> = doc.select("a[href]").iter().filter_map(|n| filename_in(&line(&n.text()))).collect();
    let folder = strong.is_none() && linked.len() >= 3;
    let weak = if folder {
        None
    } else {
        filename_in(&text_of("h2, h3, [class*='filename'], [class*='file-name'], [id*='filename']"))
    };

    let mut a = Analysis {
        filename: strong.or(weak),
        captcha: has_captcha_dom(&doc),
        listing: folder || heads.to_ascii_lowercase().contains("index of /"),
        shows_size: SIZE.is_match(&body),
        form: find_form(&doc, page, &base),
        candidates: find_candidates(&doc, &base, page, &scripts),
        ..Default::default()
    };
    let (wait, long) = waiting(&doc, &body, &scripts);
    if long && (a.form.is_none() || wait > 600) {
        a.limited = Some(wait);
    } else {
        a.wait = wait;
    }
    a.control = a.form.is_some()
        || a.candidates.iter().any(|c| c.control)
        || doc
            .select("button, a, input[type='button'], [role='button']")
            .iter()
            .any(|n| is_download_control(&describe(&n)));
    // Ein Name im Titel hilft nicht, wenn es nichts zum Herunterladen gibt
    a.gone = (a.filename.is_none() || !a.control) && GONE.is_match(&heads);
    a
}

/// Endung einer Adresse, die nach einer herunterladbaren Datei aussieht.
fn download_ext(u: &Url) -> bool {
    velo_links::is_file_name(u.path()) && !is_asset(u.path())
}

fn is_asset(path: &str) -> bool {
    velo_links::file_extension(path).is_some_and(|e| WEB_ASSETS.contains(&e.as_str()))
}

fn find_candidates(doc: &Document, base: &Url, page: &Url, scripts: &str) -> Vec<Candidate> {
    static JUMP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"location(?:\.href)?\s*=\s*["'`]([^"'`]+)["'`]|location\.(?:assign|replace)\(\s*["'`]([^"'`]+)["'`]"#)
            .unwrap()
    });
    static QUOTED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"["'`]((?:https?:)?(?:\\?/){1,2}[^"'`\s<>]{2,})["'`]"#).unwrap());

    let mut out: Vec<Candidate> = Vec::new();
    let mut index: HashMap<Url, usize> = HashMap::new();
    let mut add = |raw: &str, score: i32, control: bool, name: Option<String>, aside: bool| {
        let raw = raw.trim();
        let lower = raw.to_ascii_lowercase();
        if raw.is_empty() || raw.starts_with('#') || lower.starts_with("javascript:") || lower.starts_with("data:") {
            return;
        }
        let Ok(mut u) = base.join(raw) else { return };
        u.set_fragment(None);
        if !matches!(u.scheme(), "http" | "https") || u == *page {
            return;
        }
        let score = score + if download_ext(&u) { 4 } else { 0 };
        if score < 3 {
            return;
        }
        match index.get(&u) {
            Some(&i) => {
                let c = &mut out[i];
                c.score = c.score.max(score);
                c.control |= control;
                c.aside &= aside;
                if c.name.is_none() {
                    c.name = name;
                }
            }
            None => {
                index.insert(u.clone(), out.len());
                out.push(Candidate { url: u, score, control, name, aside });
            }
        }
    };

    for n in doc.select("a[href], area[href]").iter() {
        let href = attr(&n, "href");
        let what = describe(&n);
        // "Premium" im Dateinamen ist kein Kaufknopf
        if filename_in(&what).is_none() && (AVOID.is_match(&what) || unwanted_url(&href)) {
            continue;
        }
        let marked = n.has_attr("download");
        let worded = DOWNLOAD.is_match(&what);
        let score = 5 * i32::from(marked) + 3 * i32::from(worded) + i32::from(FREE.is_match(&what));
        let name = filename_in(&line(&n.text()));
        let aside = !marked && !worded && name.is_none();
        add(&href, score, marked || worded, name, aside);
    }
    for n in doc.select("a, button, div, span, input, li").iter() {
        for at in n.attrs() {
            let key = at.name.local.to_string();
            if !key.starts_with("data-")
                || !["url", "href", "link", "file", "download", "src"].iter().any(|k| key.contains(k))
            {
                continue;
            }
            let Some(link) = link_value(&at.value) else { continue };
            // Nachgeladenes Bild des Knopfs, nicht die Datei
            if key.contains("src") && is_asset(link.split(['?', '#']).next().unwrap_or("")) {
                continue;
            }
            let what = describe(&n);
            if unwanted(&what) {
                continue;
            }
            let control = DOWNLOAD.is_match(&what);
            add(&link, 1 + 3 * i32::from(control), control, None, false);
        }
    }
    for m in doc.select("meta[http-equiv]").iter() {
        let content = attr(&m, "content");
        if attr(&m, "http-equiv").eq_ignore_ascii_case("refresh")
            && let Some(i) = content.to_ascii_lowercase().find("url=")
        {
            add(content[i + 4..].trim().trim_matches(['\'', '"']), 4, true, None, false);
        }
    }
    for c in JUMP.captures_iter(scripts) {
        let raw = unescape_js(c.get(1).or(c.get(2)).map_or("", |m| m.as_str()));
        if !unwanted_url(&raw) {
            add(&raw, 4, true, None, false);
        }
    }
    for c in QUOTED.captures_iter(scripts) {
        add(&unescape_js(&c[1]), 0, false, None, false);
    }
    out.sort_by_key(|c| std::cmp::Reverse(c.score));
    out
}

/// Adresse aus einem Datenattribut, auch einfach base64-kodiert.
fn link_value(v: &str) -> Option<String> {
    let is_link = |s: &str| {
        (s.starts_with("http://") || s.starts_with("https://") || s.starts_with('/')) && !s.contains(char::is_whitespace)
    };
    let v = v.trim();
    if is_link(v) {
        return Some(v.to_string());
    }
    if v.len() < 8 {
        return None;
    }
    let raw = base64::engine::general_purpose::STANDARD.decode(v).ok()?;
    String::from_utf8(raw).ok().filter(|s| is_link(s))
}

fn unescape_js(s: &str) -> String {
    static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\(?:u([0-9a-fA-F]{4})|x([0-9a-fA-F]{2}))").unwrap());
    let s = HEX.replace_all(s, |c: &regex::Captures<'_>| {
        let hex = c.get(1).or(c.get(2)).map_or("", |m| m.as_str());
        u32::from_str_radix(hex, 16).ok().and_then(char::from_u32).map(String::from).unwrap_or_default()
    });
    s.replace("\\/", "/").replace("&amp;", "&")
}

fn json_links(body: &str, page: &Url) -> Vec<Candidate> {
    fn walk(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            serde_json::Value::Object(o) => o.values().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut strings = Vec::new();
    if let Ok(v) = serde_json::from_str(body) {
        walk(&v, &mut strings);
    }
    let decode = |s: &String| {
        let lower = s.to_ascii_lowercase();
        if lower.starts_with("http%3a") || lower.starts_with("https%3a") {
            percent_encoding::percent_decode_str(s).decode_utf8_lossy().into_owned()
        } else {
            s.clone()
        }
    };
    let mut out: Vec<Candidate> = strings
        .iter()
        .filter_map(|s| {
            let url = page.join(&link_value(&decode(s))?).ok()?;
            Some(Candidate { score: if download_ext(&url) { 8 } else { 4 }, url, control: true, name: None, aside: false })
        })
        .collect();
    // Symbol oder Vorschaubild neben dem eigentlichen Link
    if out.iter().any(|c| !is_asset(c.url.path())) {
        out.retain(|c| !is_asset(c.url.path()));
    }
    out.sort_by_key(|c| std::cmp::Reverse(c.score));
    out
}

fn find_form(doc: &Document, page: &Url, base: &Url) -> Option<Form> {
    let mut best: Option<(i32, Form)> = None;
    for f in doc.select("form").iter() {
        let inputs: Vec<Selection<'_>> = f.select("input").iter().collect();
        // Anmeldung, Suche, Upload: nie anfassen
        if inputs.iter().any(|i| {
            matches!(attr(i, "type").to_ascii_lowercase().as_str(), "password" | "file" | "email" | "search" | "tel")
        }) {
            continue;
        }
        let action = attr(&f, "action");
        let target = if action.trim().is_empty() { Some(page.clone()) } else { base.join(action.trim()).ok() };
        let Some(mut target) = target else { continue };
        target.set_fragment(None);
        if !same_site(&target, page) || (!action.trim().is_empty() && unwanted_url(target.path())) {
            continue;
        }
        let mut fields = Vec::new();
        let mut score = 0;
        for i in &inputs {
            let (ty, name, value) = (attr(i, "type").to_ascii_lowercase(), attr(i, "name"), attr(i, "value"));
            if name.is_empty()
                || matches!(ty.as_str(), "submit" | "button" | "image" | "reset")
                || (matches!(ty.as_str(), "checkbox" | "radio") && !i.has_attr("checked"))
            {
                continue;
            }
            // op=download1 u. ae.
            if ty == "hidden" && name.len() <= 8 && value.to_ascii_lowercase().starts_with("download") {
                score += 5;
            }
            fields.push((name, value));
        }
        // Passender Knopf: kostenlos vor neutral, nie Premium
        let buttons: Vec<Selection<'_>> = f
            .select("button, input")
            .iter()
            .filter(|n| {
                let ty = attr(n, "type").to_ascii_lowercase();
                (n.is("button") && !matches!(ty.as_str(), "button" | "reset"))
                    || (n.is("input") && matches!(ty.as_str(), "submit" | "image"))
            })
            .collect();
        let pick = buttons
            .iter()
            .map(|b| (describe(b), b))
            .filter(|(what, _)| !unwanted(what))
            .map(|(what, b)| (3 * i32::from(DOWNLOAD.is_match(&what)) + i32::from(FREE.is_match(&what)), b))
            .max_by_key(|(s, _)| *s);
        match pick {
            Some((s, b)) => {
                score += s;
                let name = attr(b, "name");
                if !name.is_empty() {
                    fields.push((name, attr(b, "value")));
                }
            }
            None if !buttons.is_empty() => continue, // nur Premium-Knoepfe
            None => {}
        }
        if DOWNLOAD.is_match(&format!("{} {} {}", attr(&f, "id"), attr(&f, "class"), attr(&f, "name"))) {
            score += 2;
        }
        if score >= 3 && best.as_ref().is_none_or(|(s, _)| score > *s) {
            let post = attr(&f, "method").eq_ignore_ascii_case("post");
            best = Some((score, Form { action: target, post, fields }));
        }
    }
    best.map(|(_, f)| f)
}

/// Wartezeit in Sekunden; `true`, wenn sie in Minuten/Stunden angegeben ist.
fn waiting(doc: &Document, body: &str, scripts: &str) -> (u64, bool) {
    static TEXT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:\bwait|\bwarte)[^0-9]{0,40}((?:\d{1,4}\s*(?:hours?|stunden?|h\b|minutes?|minuten?|min\b|seconds?|sekunden?|sec\b|s\b)(?:[\s,]|and|und)*)+)").unwrap()
    });
    static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(\d{1,4})\s*(h|st|m|s)").unwrap());
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d{1,3}").unwrap());
    static CLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:(\d{1,2}):)?(\d{1,2}):(\d{2})\b").unwrap());
    static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b(?:countdown|count_down|seconds|wait)\w*["']?\s*[=:]\s*["']?(\d{1,3})\b"#).unwrap()
    });
    let (mut secs, mut long) = (0, false);
    if let Some(c) = TEXT.captures(body) {
        for p in PART.captures_iter(&c[1]) {
            let n: u64 = p[1].parse().unwrap_or(0);
            let factor = match p[2].to_ascii_lowercase().as_str() {
                "h" | "st" => 3600,
                "m" => 60,
                _ => 1,
            };
            long |= factor > 1;
            secs += n * factor;
        }
    }
    if long {
        return (secs, true);
    }
    for n in
        doc.select("[id*='countdown'], [class*='countdown'], [id*='timer'], [class*='timer'], [id='seconds']").iter()
    {
        let text = n.text();
        if let Some(c) = CLOCK.captures(&text) {
            // "01:30"
            let n = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<u64>().ok()).unwrap_or(0);
            secs = secs.max(n(1) * 3600 + n(2) * 60 + n(3));
        } else if let Some(m) = NUMBER.find(&text) {
            secs = secs.max(m.as_str().parse().unwrap_or(0));
        }
    }
    for c in VARIABLE.captures_iter(scripts) {
        secs = secs.max(c[1].parse().unwrap_or(0));
    }
    (secs, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dateiname_aus_text() {
        for (t, want) in [
            ("Download Film 2024.mkv (1.2 GB)", Some("Film 2024.mkv")),
            ("Film.2024.German.mkv", Some("Film.2024.German.mkv")),
            ("archiv.7z.001 - Hoster", Some("archiv.7z.001")),
            ("Größe: Übung.part1.rar", Some("Übung.part1.rar")),
            ("Willkommen auf example.com", None),
            ("Version 1.2.3 ist da.", None),
            ("", None),
        ] {
            assert_eq!(filename_in(t).as_deref(), want, "{t}");
        }
    }

    #[test]
    fn gleiche_seite() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert!(same_site(&u("https://a.example.com/"), &u("https://example.com/")));
        assert!(!same_site(&u("https://a.co.uk/"), &u("https://b.co.uk/")));
        assert!(!same_site(&u("https://example.com/"), &u("https://example.org/")));
    }

    #[test]
    fn kurze_domains_und_geteilte_endungen() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert!(same_site(&u("https://www.ab.to/x"), &u("https://ab.to/")));
        assert!(same_site(&u("https://dl.1gb.de/x"), &u("https://1gb.de/")));
        assert!(!same_site(&u("https://a.com.br/"), &u("https://b.com.br/")));
    }

    #[test]
    fn eigene_adresse_ist_keine_datei() {
        let name = |host: &str, html: &str| analyze(html, &Url::parse(&format!("https://{host}/x")).unwrap()).filename;
        for (host, title, want) in [
            ("www.zeitung.pt", "Nachrichten - Zeitung.pt", None),
            ("dl.zeitung.pt", "ZEITUNG.PT", None),
            ("www.zeitung.pt", "zeitung.pt | Film.mkv", Some("Film.mkv")),
            ("www.zeitung.pt", "Film.zeitung.pt.mkv", Some("Film.zeitung.pt.mkv")),
            ("example.com", "modell.pt", Some("modell.pt")),
        ] {
            let got = name(host, &format!("<title>{title}</title>"));
            assert_eq!(got.as_deref(), want, "{host}: {title}");
        }
    }

    #[test]
    fn passt_der_name() {
        let fit = |got: &str, want: &str| {
            let mut r = Resolved::new("https://example.com/");
            r.filename = Some(got.into());
            fits_name(&r, want)
        };
        assert_eq!(fit("Film.2024.mkv", "Film 2024.mkv"), Fit::Same);
        assert_eq!(fit("[seite.com] Film 2024.mkv", "Film 2024.mkv"), Fit::Similar);
        assert_eq!(fit("DownloadManagerSetup.exe", "Setup.exe"), Fit::Renamed);
        assert_eq!(fit("a8f3.mkv", "Film.mkv"), Fit::Renamed);
        assert_eq!(fit("Setup.exe", "Film.mkv"), Fit::Different);
        assert_eq!(fit("Film.part11.rar", "Film.part1.rar"), Fit::Different);
        assert_eq!(fit("Film.part01.rar", "Film.part1.rar"), Fit::Renamed);
        assert_eq!(fit("Spiel.7z.002", "Spiel.7z.001"), Fit::Different);
        assert_eq!(fit("Film.mkv.jpg", "Film.mkv"), Fit::Different);
    }

    /// Eine oeffentliche Seite darf weder direkt noch als Listeneintrag ins lokale Netz zeigen.
    #[tokio::test]
    async fn oeffentliche_seite_kommt_nicht_ins_heimnetz() {
        let srv = velo_testserver::spawn_pages(vec![velo_testserver::Page::file("/a.zip", "a.zip", b"PK")]).await;
        let start = Url::parse("https://example.com/f").unwrap();
        let s = Session::new(Client::new(), &start, &[]);
        let local = Url::parse(&srv.url("/a.zip")).unwrap();
        let other = Url::parse(&srv.url("/a.zip").replace("127.0.0.1", "localhost")).unwrap();
        for u in [local.clone(), other] {
            assert!(matches!(s.fetch(u, None, Some(&start)).await, Ok(Answer::Other)));
        }
        // Auch nicht ungeprueft als Eintrag einer grossen Liste
        let links: String = (0..70).map(|i| format!(r#"<a href="{local}?{i}">a.zip</a>"#)).collect();
        let page = analyze(&format!("<title>Index of /</title>{links}"), &start);
        assert!(page.listing);
        assert!(s.try_candidates(&page, &start, None, &mut HashSet::new()).await.files.is_empty());
        assert!(srv.hits().is_empty());
    }
}
