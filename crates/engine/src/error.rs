use std::time::SystemTime;

use reqwest::header::{self, HeaderMap};
use thiserror::Error;

/// Absage, die sich von selbst erledigen kann
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    /// So viele Sekunden soll Velo laut Server warten
    pub retry_after: Option<u64>,
}

/// Absage, waehrend Velo selbst Plaetze bei diesem Server belegt
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crowd {
    pub refusal: Refusal,
    pub host: String,
    /// Stand von [`Engine::left`](crate::Engine::left) dabei. Ist er spaeter hoeher, wurde ein Platz frei.
    pub left: u64,
    /// So viele eigene Downloads bediente er dabei, mindestens einen
    pub others: usize,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.status.fmt(f)
    }
}

impl std::fmt::Display for Crowd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.refusal.fmt(f)
    }
}

/// Der Server kann gerade nicht, spaeter aber vielleicht schon.
pub fn is_busy(status: u16) -> bool {
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
}

/// `Retry-After` in Sekunden. Ein Datum zaehlt ab der Uhr des Servers, falls er sie nennt.
pub fn retry_after(headers: &HeaderMap) -> Option<u64> {
    let get = |name| headers.get(name).and_then(|v| v.to_str().ok()).map(str::trim);
    let value = get(header::RETRY_AFTER)?;
    value.parse().ok().or_else(|| {
        let at = httpdate::parse_http_date(value).ok()?;
        let now = get(header::DATE).and_then(|d| httpdate::parse_http_date(d).ok()).unwrap_or_else(SystemTime::now);
        Some(at.duration_since(now).unwrap_or_default().as_secs())
    })
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("Netzwerkfehler: {}", causes(.0))]
    Http(#[from] reqwest::Error),
    #[error("Server antwortet mit Status {0}")]
    Status(u16),
    /// Meist ist der Link abgelaufen
    #[error("Der Server liefert eine Webseite statt der Datei.")]
    Page,
    #[error("Server ausgelastet oder Verbindungslimit erreicht (Status {0})")]
    Throttled(Refusal),
    /// Dasselbe, aber andere Downloads von Velo belegen dort Plaetze
    #[error("Server ausgelastet oder Verbindungslimit erreicht (Status {0})")]
    Crowded(Crowd),
    /// Ueberlastet oder kurz gestoert (408, 500, 502, 504)
    #[error("Server antwortet mit Status {0}")]
    Busy(Refusal),
    #[error("Dateifehler: {0}")]
    Io(std::io::Error),
    #[error("Das Ziellaufwerk ist voll. Schaffe Platz und setze den Download dann fort.")]
    DiskFull,
    /// Alles geladen, aber nicht sicher auf der Platte
    #[error("Die Datei ließ sich nicht sicher auf die Platte schreiben: {0}")]
    Sync(std::io::Error),
    #[error("Server hat den angefragten Bereich nicht korrekt geliefert")]
    RangeMismatch,
    #[error("Verbindung vorzeitig beendet")]
    Incomplete,
    #[error("Zeitüberschreitung beim Lesen")]
    Timeout,
    #[error("Datei auf dem Server hat sich geändert, Fortsetzen nicht möglich")]
    Changed,
    #[error("Die geladene Datei ist nicht so groß wie vom Server angekündigt")]
    WrongSize,
    #[error("Abgebrochen")]
    Cancelled,
    #[error("Ungültige Adresse: {0}")]
    BadUrl(String),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => Error::DiskFull,
            _ => Error::Io(e),
        }
    }
}

impl Error {
    /// Antwort ohne Datei
    pub(crate) fn refused(resp: &reqwest::Response) -> Self {
        let status = resp.status().as_u16();
        let refusal = Refusal { status, retry_after: retry_after(resp.headers()) };
        match status {
            429 | 503 => Error::Throttled(refusal),
            s if is_busy(s) => Error::Busy(refusal),
            s => Error::Status(s),
        }
    }

    /// Absage, nach der ein spaeterer Versuch lohnt
    pub fn refusal(&self) -> Option<Refusal> {
        match self {
            Error::Throttled(r) | Error::Busy(r) => Some(*r),
            Error::Crowded(c) => Some(c.refusal),
            _ => None,
        }
    }

    /// Server signalisiert „zu viele Verbindungen“.
    pub fn is_throttle(&self) -> bool {
        matches!(self, Error::Throttled(_) | Error::Crowded(_))
    }

    /// Abgelehnt, waehrend Velo selbst Plaetze bei diesem Server belegt.
    pub fn crowd(&self) -> Option<&Crowd> {
        match self {
            Error::Crowded(c) => Some(c),
            _ => None,
        }
    }

    pub fn is_crowded(&self) -> bool {
        self.crowd().is_some()
    }

    /// So antworten Server auf einen abgelaufenen Link.
    pub fn is_expired(&self) -> bool {
        matches!(self, Error::Status(401 | 403 | 404 | 410) | Error::Page)
    }

    /// Kein Platz mehr auf dem Ziellaufwerk. Erneute Versuche helfen erst, wenn wieder Platz ist.
    pub fn is_disk_full(&self) -> bool {
        use std::io::ErrorKind::{QuotaExceeded, StorageFull};
        match self {
            Error::DiskFull => true,
            Error::Io(e) | Error::Sync(e) => matches!(e.kind(), StorageFull | QuotaExceeded),
            _ => false,
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Meldung mit allen Ursachen: erst sie sagen, ob abgelehnt wurde, die Zeit ablief oder das
/// Zertifikat nicht stimmt. Von der Adresse nur der Host, im Rest stehen oft Zugangsschluessel.
pub fn causes(e: &reqwest::Error) -> String {
    let mut text = e.to_string();
    if let Some(url) = e.url() {
        text = text.replace(url.as_str(), url.host_str().unwrap_or_default());
    }
    let mut next = std::error::Error::source(e);
    while let Some(e) = next {
        let cause = e.to_string();
        if !text.contains(&cause) {
            text = text + ": " + &cause;
        }
        next = e.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn netzwerkfehler_nennt_die_ursache_aber_nur_den_host() {
        // Freier Port, auf dem niemand antwortet
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let e = reqwest::get(format!("http://127.0.0.1:{port}/geheim.zip?token=geheim")).await.unwrap_err();
        let text = Error::from(e).to_string();
        assert!(text.starts_with("Netzwerkfehler: ") && text.contains("127.0.0.1"), "{text}");
        assert!(text.contains("(os error "), "Ursache fehlt: {text}");
        assert!(!text.contains("geheim"), "{text}");
    }
}
