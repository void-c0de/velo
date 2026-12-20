use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("Netzwerkfehler: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Server antwortet mit Status {0}")]
    Status(u16),
    #[error("Server ausgelastet oder Verbindungslimit erreicht (Status {0})")]
    Throttled(u16),
    #[error("Dateifehler: {0}")]
    Io(#[from] std::io::Error),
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

impl Error {
    /// Server signalisiert „zu viele Verbindungen“.
    pub fn is_throttle(&self) -> bool {
        matches!(self, Error::Throttled(_))
    }

    /// Kein Platz mehr auf dem Ziellaufwerk. Erneute Versuche helfen erst, wenn wieder Platz ist.
    pub fn is_disk_full(&self) -> bool {
        use std::io::ErrorKind::{QuotaExceeded, StorageFull};
        matches!(self, Error::Io(e) if matches!(e.kind(), StorageFull | QuotaExceeded))
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
