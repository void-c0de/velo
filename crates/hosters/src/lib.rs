//! Filehoster: macht aus einer Hoster-Seite (Pixeldrain, Mediafire, Google Drive, Dropbox,
//! OneDrive) die echten Download-Adressen.
//!
//! Alle Anfragen laufen ueber den Client der Engine, also auch ueber die eingestellte
//! Netzwerkschnittstelle (VPN-Bindung/Kill-Switch gilt). Captchas oder verschleierte
//! Schutzmechanismen werden nicht umgangen.

pub mod generic;

use std::sync::LazyLock;
use std::time::Duration;

use base64::Engine as _;
use regex::Regex;
use serde::Serialize;
use url::Url;
use velo_engine::reqwest::{Client, Response, StatusCode, header};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Resolved {
    /// Direkte Download-Adresse
    pub url: String,
    pub filename: Option<String>,
    pub size: Option<u64>,
    /// Header, die der Download braucht (z. B. Cookies des Hosters)
    pub headers: Vec<(String, String)>,
    /// Paketname bei Ordnern/Listen
    pub package: Option<String>,
}

impl Resolved {
    fn new(url: impl Into<String>) -> Self {
        Self { url: url.into(), filename: None, size: None, headers: vec![], package: None }
    }
}

#[derive(Debug)]
pub enum Error {
    /// Datei geloescht/nicht vorhanden
    Offline(String),
    /// Seite hat sich geaendert, Link nicht gefunden
    Parse(String),
    Network(String),
    Limited { retry_after: Option<u64> },
    /// Serverfehler, zu dem der Hoster eine Zeit (s) nennt. Keine Sperre, der Server ist nur ueberlastet.
    Busy { status: u16, retry_after: u64 },
    Captcha,
    Unsupported,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Offline(m) => write!(f, "Datei nicht mehr verfügbar: {m}"),
            Error::Parse(m) => write!(f, "Hoster-Seite nicht verstanden: {m}"),
            Error::Network(m) => write!(f, "Netzwerkfehler: {m}"),
            Error::Busy { status, .. } => write!(f, "Netzwerkfehler: HTTP {status}"),
            Error::Limited { retry_after: Some(seconds) } => {
                write!(f, "Hoster bittet um eine Wartezeit von {seconds} s")
            }
            Error::Limited { retry_after: None } => {
                write!(f, "Hoster begrenzt derzeit Anfragen. Später erneut versuchen.")
            }
            Error::Captcha => write!(f, "Der Hoster verlangt ein Captcha. Im Browser lösen und dort den Download starten."),
            Error::Unsupported => write!(f, "Hoster wird nicht unterstützt"),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// Der Hoster hat geantwortet, kann aber gerade nicht: spaeter noch einmal versuchen
    pub fn is_busy(&self) -> bool {
        match self {
            Error::Limited { .. } | Error::Busy { .. } => true,
            Error::Network(m) => {
                m.strip_prefix("HTTP ").and_then(|s| s.parse().ok()).is_some_and(velo_engine::error::is_busy)
            }
            _ => false,
        }
    }
}

impl From<velo_engine::reqwest::Error> for Error {
    fn from(e: velo_engine::reqwest::Error) -> Self {
        // Ohne Adresse: darin stehen oft Zugangsschluessel
        Error::Network(if e.is_timeout() { TOO_SLOW.into() } else { velo_engine::error::causes(&e.without_url()) })
    }
}

const TOO_SLOW: &str = "Der Hoster antwortet zu langsam.";

pub type Result<T> = std::result::Result<T, Error>;

fn check_limit(response: &Response) -> Result<()> {
    let retry_after = velo_engine::error::retry_after(response.headers());
    if response.status() == StatusCode::TOO_MANY_REQUESTS
        || (response.status() == StatusCode::SERVICE_UNAVAILABLE && retry_after.is_some())
    {
        return Err(Error::Limited { retry_after });
    }
    Ok(())
}

/// Sperre oder Serverfehler. Beides sagt nichts darueber, ob es die Datei gibt.
fn check_answer(response: &Response) -> Result<()> {
    check_limit(response)?;
    let status = response.status().as_u16();
    let busy = velo_engine::error::is_busy(status);
    if busy && let Some(retry_after) = velo_engine::error::retry_after(response.headers()) {
        return Err(Error::Busy { status, retry_after });
    }
    if busy || response.status().is_server_error() {
        return Err(Error::Network(format!("HTTP {status}")));
    }
    Ok(())
}

fn content_type(response: &Response) -> String {
    response.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_ascii_lowercase()
}

fn is_html(response: &Response) -> bool {
    content_type(response).starts_with("text/html")
}

fn header_filename(response: &Response) -> Option<String> {
    let v = response.headers().get(header::CONTENT_DISPOSITION)?;
    velo_engine::filename::from_content_disposition(std::str::from_utf8(v.as_bytes()).ok()?)
}

async fn text_of(mut response: Response) -> Result<String> {
    let ct = content_type(&response);
    Ok(generic::decode_body(&generic::read_body(&mut response).await?, &ct))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hoster {
    Pixeldrain,
    Mediafire,
    GoogleDrive,
    Dropbox,
    OneDrive,
}

fn host_is(host: &str, d: &str) -> bool {
    host == d || host.ends_with(&format!(".{d}"))
}

fn which(url: &str) -> Option<(Hoster, Url)> {
    let u = Url::parse(url).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    let path = u.path();
    let h = if host_is(&host, "pixeldrain.com") || host_is(&host, "pixeldrain.net") {
        (path.starts_with("/u/") || path.starts_with("/l/")).then_some(Hoster::Pixeldrain)?
    } else if host_is(&host, "mediafire.com") {
        (path.starts_with("/file/") || path.starts_with("/download/") || path.starts_with("/view/")).then_some(Hoster::Mediafire)?
    } else if host == "drive.google.com" || host == "docs.google.com" || host == "drive.usercontent.google.com" {
        gdrive_id(&u)?;
        Hoster::GoogleDrive
    } else if host_is(&host, "dropbox.com") {
        (path.starts_with("/s/") || path.starts_with("/scl/fi/") || path.starts_with("/scl/fo/") || path.starts_with("/sh/")).then_some(Hoster::Dropbox)?
    } else if host == "1drv.ms" || host_is(&host, "onedrive.live.com") {
        Hoster::OneDrive
    } else {
        return None;
    };
    Some((h, u))
}

/// Kennt Velo diesen Hoster-Link?
pub fn supports(url: &str) -> bool {
    which(url).is_some()
}

fn has_captcha(page: &str) -> bool {
    generic::has_captcha_dom(&dom_query::Document::from(page))
}

fn gdrive_id(u: &Url) -> Option<String> {
    // Bei mehreren Google-Konten steht "/u/1" in der Adresse
    static FILE_D: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"/file/(?:u/\d+/)?d/([A-Za-z0-9_-]{2,})").unwrap());
    static ACTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:/u/\d+)?/(?:open|uc|download)$").unwrap());
    if let Some(c) = FILE_D.captures(u.path()) {
        return Some(c[1].to_string());
    }
    if !ACTION.is_match(u.path()) {
        return None;
    }
    let id = u.query_pairs().find(|(k, _)| k == "id")?.1.into_owned();
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then_some(id)
}

const PIXELDRAIN_API: &str = "https://pixeldrain.com/api/";

pub fn pixeldrain_token(key: &str) -> Result<header::HeaderValue> {
    let key = key.trim();
    if key.is_empty() || key.len() > 512 || !key.bytes().all(|b| {
        b.is_ascii_alphanumeric() || b"-_.~+/=".contains(&b)
    }) {
        return Err(Error::Parse("ungültiger Pixeldrain-API-Schlüssel".into()));
    }
    let mut value = header::HeaderValue::from_str(&format!("Bearer {key}"))
        .map_err(|_| Error::Parse("ungültiger Pixeldrain-API-Schlüssel".into()))?;
    value.set_sensitive(true);
    Ok(value)
}

pub struct Hosters {
    pixeldrain_auth: Option<header::HeaderValue>,
    client: Client,
    /// Fuer Tests: echte Adresse -> Testserver
    overrides: Vec<(String, String)>,
    /// So lange darf eine Aufloesung insgesamt dauern
    timeout: Duration,
}

impl Hosters {
    pub fn new(client: Client) -> Self {
        Self { client, overrides: vec![], pixeldrain_auth: None, timeout: Duration::from_secs(45) }
    }

    /// Leitet Anfragen an `real` (z. B. `https://pixeldrain.com`) nach `to` um (Tests).
    pub fn with_override(mut self, real: &str, to: &str) -> Self {
        self.overrides.push((real.trim_end_matches('/').into(), to.trim_end_matches('/').into()));
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_pixeldrain_auth(mut self, token: Option<header::HeaderValue>) -> Self {
        self.pixeldrain_auth = token;
        self
    }

    fn pixeldrain_auth_for(&self, url: &str) -> Option<header::HeaderValue> {
        let api = Url::parse(&self.map(PIXELDRAIN_API)).ok()?;
        let url = Url::parse(url).ok()?;
        if url.origin() == api.origin()
            && url.username().is_empty()
            && url.password().is_none()
            && url.path().starts_with(api.path())
        {
            self.pixeldrain_auth.clone()
        } else {
            None
        }
    }

    pub fn pixeldrain_download_auth(&self, url: &str) -> Option<header::HeaderValue> {
        let base = Url::parse(&self.map("https://pixeldrain.com/api/file/")).ok()?;
        let parsed = Url::parse(url).ok()?;
        let id = parsed.path().strip_prefix(base.path())?;
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return None;
        }
        self.pixeldrain_auth_for(url)
    }

    pub async fn verify_pixeldrain_key(&self, token: header::HeaderValue) -> Result<()> {
        let target = self.map("https://pixeldrain.com/api/user");
        let response = self.client.get(&target).timeout(Duration::from_secs(15))
            .header(header::AUTHORIZATION, token).send().await?;
        check_limit(&response)?;
        if response.status() != StatusCode::OK || response.url().as_str() != target {
            return Err(Error::Network(format!("Pixeldrain hat die Anmeldung abgelehnt (HTTP {}).", response.status())));
        }
        let account: serde_json::Value = serde_json::from_str(&response.text().await?)
            .map_err(|_| Error::Parse("keine gültige Pixeldrain-Kontoantwort".into()))?;
        if account["username"].as_str().is_none_or(str::is_empty) {
            return Err(Error::Parse("keine gültige Pixeldrain-Kontoantwort".into()));
        }
        Ok(())
    }

    fn map(&self, url: &str) -> String {
        for (real, to) in &self.overrides {
            if let Some(rest) = url.strip_prefix(real.as_str()) {
                return format!("{to}{rest}");
            }
        }
        url.to_string()
    }

    /// Download-Adresse von einer Hoster-Seite: nur Webadressen, nie ins Heimnetz
    /// (ausser die Seite liegt selbst auf dem Testserver).
    fn public_link(&self, link: &str) -> Result<Url> {
        let u = Url::parse(link).map_err(|e| Error::Parse(e.to_string()))?;
        let private = u.host_str().is_none_or(generic::is_private_host) && self.overrides.is_empty();
        if !matches!(u.scheme(), "http" | "https") || private {
            return Err(Error::Parse("unzulässige Download-Adresse".into()));
        }
        Ok(u)
    }

    /// Echte Download-Adresse(n) zu einem Hoster-Link. Listen/Ordner liefern mehrere.
    pub async fn resolve(&self, url: &str) -> Result<Vec<Resolved>> {
        tokio::time::timeout(self.timeout, self.resolve_known(url))
            .await
            .map_err(|_| Error::Network(TOO_SLOW.into()))?
    }

    async fn resolve_known(&self, url: &str) -> Result<Vec<Resolved>> {
        let (h, u) = which(url).ok_or(Error::Unsupported)?;
        match h {
            Hoster::Dropbox => Ok(vec![dropbox(&u)]),
            Hoster::OneDrive => Ok(vec![onedrive(url)]),
            Hoster::Pixeldrain => self.pixeldrain(&u).await,
            Hoster::Mediafire => self.mediafire(&u).await,
            Hoster::GoogleDrive => self.gdrive(&u).await,
        }
    }

    async fn get(&self, url: &str) -> Result<Response> {
        let target = self.map(url);
        let mut request = self.client.get(&target);
        if url.starts_with(PIXELDRAIN_API)
            && let Some(auth) = self.pixeldrain_auth_for(&target)
        {
            request = request.header(header::AUTHORIZATION, auth);
        }
        let r = request.send().await?;
        check_answer(&r)?;
        Ok(r)
    }

    async fn get_text(&self, url: &str) -> Result<(StatusCode, String)> {
        let r = self.get(url).await?;
        Ok((r.status(), text_of(r).await?))
    }

    async fn pixeldrain(&self, u: &Url) -> Result<Vec<Resolved>> {
        let id = u.path().split('/').nth(2).filter(|s| !s.is_empty()).ok_or_else(|| Error::Parse("keine ID".into()))?;
        let api = "https://pixeldrain.com/api";
        let file = |id: &str, name: Option<&str>, size: Option<u64>| Resolved {
            filename: name.map(str::to_string),
            size,
            ..Resolved::new(self.map(&format!("{api}/file/{id}?download")))
        };
        let json = |s: &str| serde_json::from_str::<serde_json::Value>(s).map_err(|e| Error::Parse(e.to_string()));
        if u.path().starts_with("/l/") {
            let (st, body) = self.get_text(&format!("{api}/list/{id}")).await?;
            if st == StatusCode::NOT_FOUND {
                return Err(Error::Offline(id.into()));
            }
            let v = json(&body)?;
            pixeldrain_state(&v, id)?;
            let title = v["title"].as_str().map(str::to_string);
            let files = v["files"].as_array().ok_or_else(|| Error::Parse("keine Dateiliste".into()))?;
            Ok(files
                .iter()
                .filter_map(|f| {
                    let mut r = file(f["id"].as_str()?, f["name"].as_str(), f["size"].as_u64());
                    r.package = title.clone();
                    Some(r)
                })
                .collect())
        } else {
            let (st, body) = self.get_text(&format!("{api}/file/{id}/info")).await?;
            let v = json(&body)?;
            pixeldrain_state(&v, id)?;
            if st == StatusCode::NOT_FOUND {
                return Err(Error::Offline(v["message"].as_str().unwrap_or(id).into()));
            }
            Ok(vec![file(id, v["name"].as_str(), v["size"].as_u64())])
        }
    }

    async fn mediafire(&self, u: &Url) -> Result<Vec<Resolved>> {
        static BUTTON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?s)<a\b[^>]*\bid="downloadButton"[^>]*>"#).unwrap());
        static SCRAMBLED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"data-scrambled-url="([^"]+)""#).unwrap());
        static HREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"href="(https?://[^"]+)""#).unwrap());
        static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<div class="filename">([^<]+)</div>"#).unwrap());

        let resp = self.get(u.as_str()).await?;
        let st = resp.status();
        if st.is_success() && !is_html(&resp) {
            // Datei kommt direkt, ohne Seite davor
            let mut r = Resolved::new(self.map(u.as_str()));
            r.filename = header_filename(&resp);
            return Ok(vec![r]);
        }
        let page = text_of(resp).await?;
        if st == StatusCode::NOT_FOUND || page.contains("errorView") || page.contains("Invalid or Deleted File") {
            return Err(Error::Offline("Mediafire meldet: Datei entfernt".into()));
        }
        if has_captcha(&page) {
            return Err(Error::Captcha);
        }
        let btn = BUTTON.find(&page).ok_or_else(|| Error::Parse("kein Download-Knopf".into()))?.as_str();
        let link = if let Some(c) = SCRAMBLED.captures(btn) {
            let raw = base64::engine::general_purpose::STANDARD.decode(&c[1]).map_err(|e| Error::Parse(e.to_string()))?;
            String::from_utf8(raw).map_err(|e| Error::Parse(e.to_string()))?
        } else {
            HREF.captures(btn).map(|c| c[1].replace("&amp;", "&")).ok_or_else(|| Error::Parse("kein Link im Knopf".into()))?
        };
        let mut r = Resolved::new(self.public_link(&link)?);
        r.filename = NAME.captures(&page).map(|c| html_unescape(c[1].trim()));
        Ok(vec![r])
    }

    async fn gdrive(&self, u: &Url) -> Result<Vec<Resolved>> {
        let id = gdrive_id(u).ok_or_else(|| Error::Parse("keine Datei-ID".into()))?;
        let first = format!("https://drive.usercontent.google.com/download?id={id}&export=download&confirm=t");
        let resp = self.client.get(self.map(&first)).header(header::RANGE, "bytes=0-0").send().await?;
        check_answer(&resp)?;
        let status = resp.status();
        if status == StatusCode::NOT_FOUND {
            return Err(Error::Offline(format!("Google Drive: {status} (gelöscht oder nicht freigegeben)")));
        }
        let html = is_html(&resp);
        if status == StatusCode::FORBIDDEN && !html {
            return Err(Error::Offline(format!("Google Drive: {status} (gelöscht oder nicht freigegeben)")));
        }
        if !html && !status.is_success() {
            return Err(Error::Network(format!("HTTP {}", status.as_u16())));
        }
        if !html {
            // kommt direkt (kleine Datei)
            let mut r = Resolved::new(self.map(&first));
            r.filename = header_filename(&resp);
            return Ok(vec![r]);
        }
        let page = text_of(resp).await?;
        if has_captcha(&page) {
            return Err(Error::Captcha);
        }
        if status == StatusCode::FORBIDDEN {
            return Err(Error::Offline(format!("Google Drive: {status} (gelöscht oder nicht freigegeben)")));
        }
        let doc = dom_query::Document::from(page.as_str());
        let form = doc.select("form#download-form");
        let Some(action) = form.attr("action") else {
            // Zu oft geladen: geht nach einiger Zeit wieder
            return Err(if page.contains("Quota exceeded") {
                Error::Limited { retry_after: None }
            } else {
                Error::Parse("Google verlangt eine Anmeldung oder die Datei ist privat".into())
            });
        };
        let action = Url::parse(&first).and_then(|base| base.join(&action)).map_err(|e| Error::Parse(e.to_string()))?;
        let mut target = self.public_link(action.as_str())?;
        {
            // Wie im Browser: die Felder ersetzen vorhandene Parameter
            let mut q = target.query_pairs_mut();
            q.clear();
            for i in form.select("input[type='hidden'][name]").iter() {
                q.append_pair(&i.attr("name").unwrap_or_default(), &i.attr("value").unwrap_or_default());
            }
        }
        let mut r = Resolved::new(target);
        r.filename =
            doc.select(".uc-name-size a").iter().next().map(|n| n.text().trim().to_string()).filter(|n| !n.is_empty());
        Ok(vec![r])
    }
}

/// Meldet Pixeldrain eine Sperre (`availability`) oder einen Fehler (`value`)?
fn pixeldrain_state(v: &serde_json::Value, id: &str) -> Result<()> {
    let failed = v["success"] == serde_json::Value::Bool(false);
    let code = v["availability"].as_str().or_else(|| v["value"].as_str().filter(|_| failed)).unwrap_or("");
    if code.contains("captcha") {
        return Err(Error::Captcha);
    }
    if code.contains("limited") {
        return Err(Error::Limited { retry_after: None });
    }
    if failed {
        return Err(Error::Offline(v["message"].as_str().unwrap_or(id).into()));
    }
    Ok(())
}

fn dropbox(u: &Url) -> Resolved {
    let mut u = u.clone();
    let pairs: Vec<(String, String)> =
        u.query_pairs().filter(|(k, _)| k != "dl" && k != "raw").map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    u.query_pairs_mut().clear().extend_pairs(pairs).append_pair("dl", "1");
    let mut r = Resolved::new(u.to_string());
    // Ordner und Adressen ohne Dateinamen: der Name steht erst in der Antwort
    let parts = u.path_segments().map_or(0, |p| p.filter(|s| !s.is_empty()).count());
    if (u.path().starts_with("/s/") && parts >= 3) || (u.path().starts_with("/scl/fi/") && parts >= 4) {
        r.filename = velo_engine::filename::from_url(u.as_str());
    }
    r
}

/// OneDrive-Freigabelinks ueber die offizielle Shares-API laden.
fn onedrive(url: &str) -> Resolved {
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(url);
    Resolved::new(format!("https://api.onedrive.com/v1.0/shares/u!{b64}/root/content"))
}

fn html_unescape(s: &str) -> String {
    s.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_ins_heimnetz_werden_abgelehnt() {
        let h = Hosters::new(Client::new());
        for u in ["http://192.168.178.1/reboot", "http://localhost:8080/x", "http://[::1]/x", "file:///C:/x.zip", "javascript:void(0)"] {
            assert!(matches!(h.public_link(u), Err(Error::Parse(_))), "{u}");
        }
        assert!(h.public_link("https://download1.example.com/x/Neu.7z").is_ok());
    }
}
