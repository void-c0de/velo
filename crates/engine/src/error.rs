use thiserror::Error;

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
    Throttled(u16),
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
    /// Server signalisiert „zu viele Verbindungen“.
    pub fn is_throttle(&self) -> bool {
        matches!(self, Error::Throttled(_))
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
